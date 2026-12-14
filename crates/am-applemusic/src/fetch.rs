//! Byte range download and FairPlay decryption of an Apple track.
//!
//! ## Shape of the result
//!
//! The output is a **clear** fragmented MP4 on disk:
//!
//! 1. the init segment is downloaded and its `enca` sample entry is retyped to `alac`
//!    (the `sinf` child is dropped with it, since the samples are about to be clear);
//! 2. every audio fragment is downloaded by byte range, each `trun` sample is
//!    decrypted with the track template, the encryption boxes (`senc`, `saiz`,
//!    `saio`, `sbgp`, `sgpd`, `pssh`) are removed and the offsets adjusted.
//!
//! Why `saio`: the sample offsets in `trun` are relative to the *mdat* payload, and
//! removing bytes from the `moof` shifts every one of them. Recomputing them is the
//! most error-prone part of the rewrite, so it is done in one place
//! ([`rewrite_fragment`]) instead of spread through the fetcher.

use bytes::Bytes;
use reqwest::header::RANGE;
use reqwest::Client;
use std::path::Path;
use tokio::io::AsyncWriteExt;
use url::Url;

use am_core::SourceQuality;
use am_fairplay::Template;

use crate::error::{AppleError, Result};
use crate::fmp4;
use crate::manifest::{self, MediaPlaylist, Segment};

/// Downloads and decryption summary.
#[derive(Debug, Clone, PartialEq)]
pub struct FetchReport {
    pub bytes: u64,
    pub fragments: usize,
    pub samples: usize,
    pub quality: SourceQuality,
    pub key_source: String,
    /// True when every fragment reused one context although the track needs per-key
    /// contexts: only the first fragment is then guaranteed correct.
    pub preshare_partial: bool,
}

/// Everything the fetcher needs.
pub struct FetchJob<'a> {
    pub http: Client,
    pub master_url: String,
    /// Song id, needed by key services that handshake per track.
    pub adam_id: String,
    /// `Some` forces a rendition, `None` picks the best one.
    pub quality: Option<SourceQuality>,
    pub keys: &'a dyn crate::key_source::KeySource,
    /// Cap on the media bytes actually written.
    pub max_bytes: Option<u64>,
    pub prefer_high_res: bool,
}

/// Downloads and decrypts one track into `out_path`.
pub async fn fetch_track(
    job: &FetchJob<'_>,
    out_path: &Path,
    mut on_progress: impl FnMut(u64, Option<u64>),
) -> Result<FetchReport> {
    // 1. master playlist -> rendition.
    let master_text = get_text(&job.http, &job.master_url).await?;
    let master = manifest::parse_master(&master_text);
    manifest::validate(&master)?;

    let chosen = match &job.quality {
        Some(q) => {
            let found = master
                .renditions
                .iter()
                .find(|r| r.quality == *q)
                .ok_or_else(|| {
                    AppleError::NoRendition(format!("{} not in manifest", q.codec.as_str()))
                })?;
            found.clone()
        }
        None => manifest::select_rendition(&master, job.prefer_high_res)
            .cloned()
            .ok_or_else(|| AppleError::NoRendition("no rendition".into()))?,
    };

    // 2. media playlist.
    let master_base = Url::parse(&job.master_url)?;
    let rendition_url = resolve(&master_base, &chosen.uri)?;
    let media_text = get_text(&job.http, &rendition_url).await?;
    let media_base = Url::parse(&rendition_url)?;
    let media = manifest::parse_media(&media_text);
    if media.segments.is_empty() {
        return Err(AppleError::Manifest(
            "media playlist has no segments".into(),
        ));
    }

    // 3. templates, resolved lazily per key and cached.
    let mut templates: std::collections::HashMap<String, Template> =
        std::collections::HashMap::new();

    // 4. init segment, retyped once.
    let mut init = Vec::new();
    if let Some(map) = &media.map {
        let raw = get_range(&job.http, &resolve(&media_base, map)?, media.map_range).await?;
        let entry = fmp4::parse_init(&raw)?;
        let target = alac_fourcc(entry.format)?;
        let retyped = fmp4::retype_init(&raw, target, true)?;
        // The init only declares one fragment length; publish the real duration.
        let total: f64 = media.segments.iter().filter_map(|s| s.duration).sum();
        init = fmp4::patch_durations(&retyped, total)?;
    }

    // 5. fragments.
    let total = media.segments.len();
    let mut report = FetchReport {
        bytes: 0,
        fragments: 0,
        samples: 0,
        quality: chosen.quality,
        key_source: job.keys.describe(),
        preshare_partial: false,
    };
    let mut foreign_keys = 0usize;
    // Judge from the playlist, not from the fragments actually downloaded: a one second
    // probe never reaches the second segment, yet the track still needs per-key contexts.
    let playlist_needs_per_key = media
        .segments
        .iter()
        .any(|s| s.key.as_deref() != Some(crate::manifest::PRESHARE_URI));

    let mut file = tokio::fs::File::create(out_path).await?;
    file.write_all(&init).await?;
    report.bytes += init.len() as u64;

    for (index, segment) in media.segments.iter().enumerate() {
        let raw = get_segment(&job.http, segment, &media_base).await?;
        let Some((fragment, _end)) = fmp4::parse_fragment(&raw, 0)? else {
            break;
        };
        let template = match &segment.key {
            Some(key) => {
                if key != crate::manifest::PRESHARE_URI {
                    foreign_keys += 1;
                }
                if !templates.contains_key(key) {
                    let template = job.keys.template(&job.adam_id, key).await?;
                    templates.insert(key.clone(), template);
                }
                templates.get(key)
            }
            None => None,
        };
        let Some(template) = template else {
            // No key for this fragment: write it through untouched.
            file.write_all(&raw).await?;
            report.fragments += 1;
            continue;
        };

        // Decrypt each sample in place.
        let mut payload: Vec<u8> = Vec::with_capacity(fragment.mdat_len);
        let mut remaining = fragment.mdat_len;
        let mut cursor = fragment.mdat_payload;
        for size in &fragment.sample_sizes {
            let len = usize::try_from(*size)
                .map_err(|_| AppleError::Manifest("sample too large".into()))?;
            let take = len.min(remaining);
            let sample = &raw[cursor..cursor + take];
            let plain = am_fairplay::decrypt(template, sample);
            payload.extend_from_slice(&plain);
            cursor += take;
            remaining -= take;
            report.samples += 1;
        }
        let rebuilt = rewrite_fragment(&raw[..], &fragment, &payload)?;
        file.write_all(&rebuilt).await?;
        report.bytes += rebuilt.len() as u64;
        report.fragments += 1;

        on_progress(report.bytes, job.max_bytes);
        if job.max_bytes.is_some_and(|m| report.bytes >= m) {
            break;
        }
        tracing::debug!(?index, ?total, "segment decrypted");
    }

    file.flush().await?;
    report.preshare_partial =
        job.keys.content_independent() && (foreign_keys > 0 || playlist_needs_per_key);
    Ok(report)
}

/// Picks the fourcc to retype an entry to.
fn alac_fourcc(entry: fmp4::FourCc) -> Result<fmp4::FourCc> {
    if &entry == b"enca" {
        Ok(*b"alac")
    } else {
        Ok(entry)
    }
}

/// Resolves `uri` against `base`, keeping absolute uris untouched.
fn resolve(base: &Url, uri: &str) -> Result<String> {
    if let Ok(absolute) = Url::parse(uri) {
        return Ok(absolute.to_string());
    }
    Ok(base.join(uri)?.to_string())
}

async fn get_segment(http: &Client, segment: &Segment, base: &Url) -> Result<Bytes> {
    let url = resolve(base, &segment.uri)?;
    get_range(http, &url, segment.range).await
}

/// GETs `url`, optionally restricted to a byte range.
async fn get_range(http: &Client, url: &str, range: Option<(u64, Option<u64>)>) -> Result<Bytes> {
    match range {
        None => Ok(Bytes::from(get_bytes(http, url).await?)),
        Some((len, None)) => {
            let resp = http
                .get(url)
                .header(RANGE, format!("bytes=0-{}", len - 1))
                .send()
                .await?;
            if !resp.status().is_success() {
                return Err(AppleError::Rejected {
                    status: resp.status().as_u16(),
                    body: resp.text().await.unwrap_or_default(),
                });
            }
            Ok(resp.bytes().await?)
        }
        Some((len, Some(off))) => {
            let end = off + len - 1;
            let resp = http
                .get(url)
                .header(RANGE, format!("bytes={off}-{end}"))
                .send()
                .await?;
            if !resp.status().is_success() {
                return Err(AppleError::Rejected {
                    status: resp.status().as_u16(),
                    body: resp.text().await.unwrap_or_default(),
                });
            }
            Ok(resp.bytes().await?)
        }
    }
}

/// Rebuilds a fragment with plaintext `payload`.
///
/// The `moof` is re-emitted without its encryption boxes, and every `trun`
/// `data_offset` is shifted up by the number of bytes removed.
pub fn rewrite_fragment(
    _original: &[u8],
    fragment: &fmp4::Fragment,
    payload: &[u8],
) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(fragment.moof.len() + payload.len());
    // Walking the original `moof` lets us drop encryption children in one pass.
    let mut removed: usize = 0;
    for b in fmp4::boxes(&fragment.moof, 0, fragment.moof.len())? {
        if is_encryption_box(&b.fourcc) {
            removed += b.header_len + b.body_len;
            continue;
        }
        let mut body = b.body(&fragment.moof).to_vec();
        if b.fourcc == *b"trun" {
            body = shift_trun_offsets(&body, removed)?;
        } else if b.fourcc == *b"traf" {
            // Apple points at sample description 2, we ship a single entry.
            body = retarget_description(&body)?;
        }
        // 32-bit box header: size then type.
        let size = u32::try_from(8 + body.len())
            .map_err(|_| AppleError::Manifest("box too large".into()))?;
        out.extend_from_slice(&size.to_be_bytes());
        out.extend_from_slice(&b.fourcc);
        out.extend_from_slice(&body);
    }
    // mdat with the plaintext payload.
    out.extend_from_slice(&((payload.len() + 8) as u32).to_be_bytes());
    out.extend_from_slice(b"mdat");
    out.extend_from_slice(payload);
    Ok(out)
}

fn is_encryption_box(fourcc: &fmp4::FourCc) -> bool {
    matches!(
        fourcc,
        b"pssh" | b"senc" | b"saiz" | b"saio" | b"sbgp" | b"sgpd"
    )
}

/// Forces every `tfhd` inside a `traf` to use sample description index 1.
///
/// The source addresses entry 2 because Apple ships two identical entries; we produce
/// one, and Symphonia refuses a table with more than one.
fn retarget_description(traf_body: &[u8]) -> Result<Vec<u8>> {
    let mut out = traf_body.to_vec();
    for bar in fmp4::boxes(traf_body, 0, traf_body.len())? {
        if bar.fourcc != *b"tfhd" || bar.body_len < 12 {
            continue;
        }
        let body = bar.body(traf_body);
        let flags = u32::from_be_bytes([body[0], body[1], body[2], body[3]]);
        if flags & 0x2 == 0 {
            continue;
        }
        // version/flags (4) + track_ID (4), then the index.
        let at = bar.start + bar.header_len + 8;
        out[at..at + 4].copy_from_slice(&1u32.to_be_bytes());
    }
    Ok(out)
}

/// Adds `removed` to every `data_offset` in a `trun` body.
fn shift_trun_offsets(body: &[u8], removed: usize) -> Result<Vec<u8>> {
    if removed == 0 || body.len() < 8 {
        return Ok(body.to_vec());
    }
    let mut out = body.to_vec();
    let flags = u32::from_be_bytes([out[0], out[1], out[2], out[3]]);
    if flags & 0x1 == 0 {
        return Ok(out);
    }
    let mut off = 8;
    let count = u32::from_be_bytes([out[4], out[5], out[6], out[7]]) as usize;
    for _ in 0..count {
        if flags & 0x200 != 0 {
            off += 4;
        }
        if flags & 0x400 != 0 {
            off += 4;
        }
        if flags & 0x800 != 0 {
            off += 4;
        }
    }
    if off + 4 > out.len() {
        return Err(AppleError::Manifest("trun data_offset truncated".into()));
    }
    let value = u32::from_be_bytes([out[off], out[off + 1], out[off + 2], out[off + 3]]);
    let shifted = u32::try_from(value as usize + removed)
        .map_err(|_| AppleError::Manifest("offset overflow".into()))?;
    out[off..off + 4].copy_from_slice(&shifted.to_be_bytes());
    Ok(out)
}

async fn get_text(http: &Client, url: &str) -> Result<String> {
    let resp = http.get(url).send().await?;
    if !resp.status().is_success() {
        return Err(AppleError::Rejected {
            status: resp.status().as_u16(),
            body: resp.text().await.unwrap_or_default(),
        });
    }
    Ok(resp.text().await?)
}

async fn get_bytes(http: &Client, url: &str) -> Result<Vec<u8>> {
    let resp = http.get(url).send().await?;
    if !resp.status().is_success() {
        return Err(AppleError::Rejected {
            status: resp.status().as_u16(),
            body: resp.text().await.unwrap_or_default(),
        });
    }
    Ok(resp.bytes().await?.to_vec())
}

/// Reads a fragment straight out of a byte buffer (used by tests).
pub fn read_fragment(data: &[u8], start: usize) -> Result<Option<(fmp4::Fragment, usize)>> {
    fmp4::parse_fragment(data, start)
}

/// Total bytes of a media playlist's segments.
pub fn playlist_bytes(media: &MediaPlaylist) -> std::time::Duration {
    let secs: f64 = media.segments.iter().filter_map(|s| s.duration).sum();
    std::time::Duration::from_secs_f64(secs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retypes_enca_to_alac() {
        assert_eq!(alac_fourcc(*b"enca").expect("fourcc"), *b"alac");
        assert_eq!(alac_fourcc(*b"alac").expect("fourcc"), *b"alac");
        assert_eq!(alac_fourcc(*b"ec-3").expect("fourcc"), *b"ec-3");
    }

    #[test]
    fn trun_offset_is_shifted() {
        // flags = data_offset present only; count 0.
        let mut body = Vec::new();
        body.extend_from_slice(&1u32.to_be_bytes());
        body.extend_from_slice(&0u32.to_be_bytes());
        body.extend_from_slice(&100u32.to_be_bytes());
        let shifted = shift_trun_offsets(&body, 20).expect("shift");
        assert_eq!(
            u32::from_be_bytes([shifted[8], shifted[9], shifted[10], shifted[11]]),
            120
        );
    }

    #[test]
    fn playlist_duration_sums() {
        let media = manifest::parse_media("#EXTINF:4.5,\nhttps://x\n#EXTINF:5.5,\nhttps://y\n");
        assert_eq!(playlist_bytes(&media), std::time::Duration::from_secs(10));
    }

    #[test]
    fn ignored_fragments_pass_through() {
        let fragment = fmp4::Fragment {
            moof: Vec::new(),
            data_offset: 0,
            sample_sizes: vec![],
            mdat_payload: 0,
            mdat_len: 0,
            senc: None,
        };
        let out = rewrite_fragment(&[], &fragment, &[1, 2, 3]).expect("rewrite");
        assert_eq!(out.len(), 8 + 3);
        assert_eq!(&out[4..8], b"mdat");
    }
}
