//! Apple Music as an engine source.
//!
//! The engine has no idea where samples come from, so an Apple track is simply a
//! [`TrackSource`] like any other. Opening one performs the full network path:
//!
//! ```text
//! song id -> metadata -> enhancedHls master -> rendition -> media playlist
//!         -> ranged download -> FairPlay sample decryption -> clear fMP4 on disk
//! ```
//!
//! Everything after the fetch is local, which is why `open` can be a blocking call
//! used directly from the decode thread.

use std::path::PathBuf;
use std::time::Duration;

use am_audio::source::{FileTrackSource, SourceHint, TrackSource};
use am_core::{Codec, Id, SourceQuality};

use crate::client::AppleClient;
use crate::error::{AppleError, Result};
use crate::fetch::{fetch_track, FetchJob};
use crate::key_source::KeySource;
use crate::manifest;

/// A downloaded Apple track: a temporary clear file plus the measured quality.
pub struct AppleTrackSource {
    file: FileTrackSource,
    _temp: Option<tempfile::TempPath>,
    label: String,
    quality: SourceQuality,
    duration: Option<Duration>,
    bytes: u64,
    preshare_partial: bool,
}

impl AppleTrackSource {
    /// Resolves `song_id` and downloads it next to a temporary file.
    ///
    /// `preferred` forces a rendition, `None` takes the best one. Progress is
    /// reported through `on_progress` so the UI stays responsive during a long fetch.
    #[allow(clippy::too_many_arguments)]
    pub async fn open(
        client: &AppleClient,
        song_id: &str,
        keys: &dyn KeySource,
        preferred: Option<SourceQuality>,
        prefer_high_res: bool,
        max_bytes: Option<u64>,
        hiro: Option<&crate::hiro::HiroEngine>,
        on_progress: impl FnMut(u64, Option<u64>),
    ) -> Result<Self> {
        // 1. Metadata, and the only field we care about: the manifest url.
        let song = client.song(song_id).await?;

        // Optional path: let Hiro do the handshake and write the file.
        if let Some(engine) = hiro {
            if !crate::hiro::state_ready(&engine.state_dir) {
                return Err(AppleError::KeySource(
                    "hiro non ÃƒÂ¨ inizializzato: esegui device new e login".into(),
                ));
            }
            let url = song
                .attributes
                .url
                .clone()
                .unwrap_or_else(|| format!("https://music.apple.com/song/{song_id}"));
            let declared = match preferred {
                Some(q) => q,
                None => {
                    let available = crate::account::available_qualities(client, song_id).await?;
                    *available
                        .first()
                        .ok_or_else(|| AppleError::NoRendition(song_id.to_string()))?
                }
            };
            let temp = tempfile::Builder::new()
                .prefix("apple-")
                .suffix(".m4a")
                .tempfile()?
                .into_temp_path();
            // Hiro writes the file itself, and on Windows it cannot replace one we hold
            // open, so the pre-created path is removed first.
            std::fs::remove_file(&temp).ok();
            crate::hiro::download(
                engine,
                &url,
                &crate::hiro::quality_argument(&declared),
                temp.as_ref() as &std::path::Path,
            )
            .await?;
            let bytes = std::fs::metadata(temp.as_ref() as &std::path::Path)
                .map(|m| m.len())
                .unwrap_or(0);
            return Ok(Self {
                file: FileTrackSource::open_with_hint(
                    temp.as_ref() as &std::path::Path,
                    Some(SourceHint::from_quality(&declared)),
                )?,
                _temp: Some(temp),
                label: format!("hiro:{}", song_id),
                quality: declared,
                duration: None,
                bytes,
                preshare_partial: false,
            });
        }

        let master_url = song
            .attributes
            .extended_asset_urls
            .and_then(|u| u.enhanced_hls)
            .ok_or_else(|| AppleError::NoRendition(song_id.to_string()))?;

        // 2. Fetch and decrypt. The suffix matters: the decoder probes by extension.
        let temp = tempfile::Builder::new()
            .prefix("apple-")
            .suffix(".m4a")
            .tempfile()?
            .into_temp_path();
        let http = client.http_client();
        let job = FetchJob {
            http,
            master_url,
            adam_id: song_id.to_string(),
            quality: preferred,
            keys,
            max_bytes,
            prefer_high_res,
        };
        let report = fetch_track(&job, temp.as_ref() as &std::path::Path, on_progress).await?;
        let label = format!("apple:{}", song_id);
        Ok(Self {
            file: FileTrackSource::open_with_hint(
                temp.as_ref() as &std::path::Path,
                Some(SourceHint::from_quality(&report.quality)),
            )?,
            _temp: Some(temp),
            label,
            quality: report.quality,
            duration: None,
            bytes: report.bytes,
            preshare_partial: report.preshare_partial,
        })
    }

    /// Bytes of the decrypted file, for diagnostics.
    pub fn downloaded_bytes(&self) -> u64 {
        self.bytes
    }

    /// True when a single context had to cover keys it was not captured for.
    pub fn preshare_partial(&self) -> bool {
        self.preshare_partial
    }
}

impl TrackSource for AppleTrackSource {
    fn describe(&self) -> String {
        self.label.clone()
    }

    fn quality(&self) -> SourceQuality {
        self.quality
    }

    fn duration(&self) -> Option<Duration> {
        self.duration
    }

    fn read(&mut self, out: &mut [u8]) -> am_audio::error::Result<usize> {
        self.file
            .read(out)
            .map_err(|e| am_audio::error::EngineError::Source(e.to_string()))
    }

    fn seek(&mut self, to: Duration) -> am_audio::error::Result<()> {
        self.file
            .seek(to)
            .map_err(|e| am_audio::error::EngineError::Source(e.to_string()))
    }

    fn is_exhausted(&self) -> bool {
        self.file.is_exhausted()
    }
}

/// The codec an Apple rendition decodes to.
pub fn codec_of(quality: &SourceQuality) -> Codec {
    quality.codec
}

/// Parses a rendition list into qualities, best first.
pub fn qualities(master: &manifest::MasterPlaylist) -> Vec<SourceQuality> {
    manifest::all_qualities(master)
}

/// Song entry point helper.
pub fn song_id(id: &str) -> Id {
    Id::new(id)
}

/// Path used by the diagnostics panel to describe the fetch target.
pub fn describe_source(id: &str) -> PathBuf {
    PathBuf::from(format!("apple://{id}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn id_wraps() {
        assert_eq!(song_id("123").as_str(), "123");
    }

    #[test]
    fn codec_reports_through() {
        let q = SourceQuality::new(
            Codec::Alac,
            am_core::SampleKind::S24,
            192_000,
            am_core::ChannelLayout::Stereo,
        );
        assert_eq!(codec_of(&q), Codec::Alac);
    }
}
