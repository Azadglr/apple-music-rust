//! External engine: Hiro.
//!
//! FairPlay contexts are per track, and obtaining them needs an Apple-side handshake.
//! Without a Linux key service the native path can only cover the first fragment, so an
//! optional subprocess engine is offered: [Hiro](https://github.com/SyngUp/Hiro) is a
//! pure-Python client that performs the handshake itself and writes a finished lossless
//! file.
//!
//! The app keeps its own catalog, quality measurement, engine and DSP; Hiro is used only
//! to produce the file. That keeps the boundary the same as a key service, with the
//! trade-off of a full download before playback can start.

use std::path::{Path, PathBuf};
use std::process::Stdio;

use tokio::process::Command;

use crate::error::{AppleError, Result};

/// How to invoke Hiro.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HiroEngine {
    /// Interpreter, usually `python`.
    pub python: String,
    /// Hiro state directory (device identity + session).
    pub state_dir: PathBuf,
}

impl HiroEngine {
    pub fn new(python: impl Into<String>, state_dir: impl Into<PathBuf>) -> Self {
        Self {
            python: python.into(),
            state_dir: state_dir.into(),
        }
    }
}

/// Whether the device is provisioned already.
pub fn state_ready(state_dir: &Path) -> bool {
    state_dir.join("device.json").is_file() && state_dir.join("session.json").is_file()
}

/// Runs `hiro run` for `url`, writing the result to `out`.
///
/// `quality` is the HLS group id we already measured, so Hiro takes exactly the tier the
/// manifest advertised instead of guessing.
pub async fn download(engine: &HiroEngine, url: &str, quality: &str, out: &Path) -> Result<()> {
    let mut command = Command::new(&engine.python);
    // Without this a console window flashes on Windows for every track.
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let output = command
        .arg("-m")
        .arg("hiro")
        .arg("run")
        .arg(url)
        .arg("--quality")
        .arg(quality)
        .arg("--state")
        .arg(&engine.state_dir)
        .arg("-o")
        .arg(out)
        .arg("--no-artwork")
        .arg("--no-lyrics")
        .arg("--no-sidecars")
        .arg("--overwrite")
        .arg("--quiet")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .await
        .map_err(|e| AppleError::KeySource(format!("impossibile avviare hiro: {e}")))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let line = stderr
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("errore sconosciuto")
            .trim()
            .to_string();
        return Err(AppleError::KeySource(format!("hiro: {line}")));
    }
    if !out.is_file() {
        return Err(AppleError::KeySource("hiro non ha scritto il file".into()));
    }
    Ok(())
}

/// The HLS group id to ask Hiro for, from a measured quality.
pub fn quality_argument(quality: &am_core::SourceQuality) -> String {
    let channels = match quality.channels {
        am_core::ChannelLayout::Mono => "mono",
        am_core::ChannelLayout::Stereo => "stereo",
        am_core::ChannelLayout::Multi(_) => "stereo",
    };
    match (quality.codec, quality.bit_depth()) {
        (am_core::Codec::Alac, Some(depth)) => {
            format!("audio-alac-{channels}-{}-{depth}", quality.sample_rate)
        }
        _ => "alac".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use am_core::{ChannelLayout, Codec, SampleKind, SourceQuality};

    #[test]
    fn group_id_is_rebuilt_from_the_quality() {
        let q = SourceQuality::new(Codec::Alac, SampleKind::S24, 192_000, ChannelLayout::Stereo);
        assert_eq!(quality_argument(&q), "audio-alac-stereo-192000-24");
    }

    #[test]
    fn lossy_falls_back_to_the_plain_name() {
        let q = SourceQuality::new(Codec::Aac, SampleKind::S16, 48_000, ChannelLayout::Stereo);
        assert_eq!(quality_argument(&q), "alac");
    }

    #[test]
    fn readiness_needs_both_files() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert!(!state_ready(dir.path()));
        std::fs::write(dir.path().join("device.json"), b"{}").expect("write");
        assert!(!state_ready(dir.path()));
        std::fs::write(dir.path().join("session.json"), b"{}").expect("write");
        assert!(state_ready(dir.path()));
    }
}
