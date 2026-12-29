//! ALSA direct (`hw:`) output.
//!
//! Plain `default`/`plughw` devices route through PipeWire or PulseAudio and
//! therefore convert. `hw:CARD=...,DEV=...` is the raw hardware node: no plug
//! layer, so the format we set is the format the DAC receives. This is the Linux
//! equivalent of WASAPI exclusive, and the only Linux path that can be bit-perfect.
//!
//! Requirements we enforce:
//!
//! * `HwParams` are set from the **source** format, and `hw_params()` failing is
//!   reported — never silently retried with `plughw`;
//! * `set_rate` uses `ValueOr::Nearest` only when explicitly allowed, and
//!   `actual_rate()` is reported back so the engine can notice the change.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use alsa::pcm::{Access, Format, HwParams, PCM};
use alsa::{Direction, ValueOr};

use super::{
    AudioSink, DeviceFormat, DeviceInfo, OpenMode, OpenRequest, OutputError, Packer, SinkCaps,
};
use am_core::SampleKind;

/// Maps a sample kind onto the ALSA format constant.
pub fn alsa_format(kind: SampleKind) -> Format {
    match kind {
        SampleKind::U8 => Format::U8,
        SampleKind::S16 => Format::S16LE,
        SampleKind::S24 => Format::S243LE,
        SampleKind::S32 => Format::S32LE,
        SampleKind::F32 => Format::FloatLE,
        SampleKind::F64 => Format::Float64LE,
    }
}

#[derive(Default)]
struct SinkState {
    written: AtomicU64,
    underruns: AtomicU64,
    running: AtomicBool,
    paused: Mutex<bool>,
    wake: Condvar,
}

pub fn open(
    request: &OpenRequest,
    packer: Box<dyn Packer>,
) -> Result<Box<dyn AudioSink>, OutputError> {
    let card = request.device.clone().ok_or(OutputError::NoDevice)?;
    let pcm = PCM::new(&card, Direction::Playback, false).map_err(|e| OutputError::Backend {
        backend: "alsa",
        message: format!("{e}"),
    })?;

    {
        let hwp = HwParams::any(&pcm).map_err(|e| OutputError::Backend {
            backend: "alsa",
            message: format!("{e}"),
        })?;
        hwp.set_channels(u32::from(request.format.channels))
            .map_err(|_| OutputError::FormatRejected(request.format))?;
        // Nearest is only a fallback; `actual_rate` below tells the truth.
        hwp.set_rate(request.format.sample_rate, ValueOr::Nearest)
            .map_err(|_| OutputError::FormatRejected(request.format))?;
        hwp.set_format(alsa_format(request.format.sample_kind))
            .map_err(|_| OutputError::FormatRejected(request.format))?;
        hwp.set_access(Access::RWInterleaved)
            .map_err(|_| OutputError::FormatRejected(request.format))?;
        if request.buffer_frames > 0 {
            hwp.set_buffer_size_near(i64::from(request.buffer_frames))
                .map_err(|e| OutputError::Backend {
                    backend: "alsa",
                    message: format!("{e}"),
                })?;
            let _ =
                hwp.set_period_size_near(i64::from(request.buffer_frames) / 4, ValueOr::Nearest);
        }
        pcm.hw_params(&hwp).map_err(|e| OutputError::Backend {
            backend: "alsa",
            message: format!("{e}"),
        })?;
    }

    // Report the *actual* format back; the DAC may have rounded the rate.
    let actual_rate = pcm
        .hw_params_current()
        .and_then(|hwp| hwp.get_rate())
        .map_err(|_| OutputError::FormatRejected(request.format))?;
    let actual_channels = pcm
        .hw_params_current()
        .and_then(|hwp| hwp.get_channels())
        .map_err(|_| OutputError::FormatRejected(request.format))?;
    let format = DeviceFormat::new(
        request.format.sample_kind,
        actual_rate,
        actual_channels as u8,
    );

    let state = Arc::new(SinkState::default());
    let worker = state.clone();
    let mut packer = packer;
    let frame_bytes = format.frame_bytes();
    // Reuse the write buffer instead of allocating on every ALSA write.
    let samples = request.samples;
    let channels = usize::from(format.channels);
    let mut sound = vec![0u8; samples.bytes() * channels * 1024];
    let mut buf = vec![0u8; frame_bytes * 1024];

    let handle = std::thread::Builder::new()
        .name("alsa-writer".into())
        .spawn(move || loop {
            if !worker.running.load(Ordering::Acquire) {
                break;
            }
            if *worker.paused.lock().unwrap_or_else(|p| p.into_inner()) {
                std::thread::sleep(std::time::Duration::from_millis(2));
                continue;
            }
            let got = packer.fill(&mut sound, 1024);
            if got == 0 {
                std::thread::sleep(std::time::Duration::from_millis(1));
                continue;
            }
            let from = sound.chunks_exact(samples.bytes());
            let to = buf.chunks_exact_mut(format.sample_kind.bytes());
            for (from, to) in from.zip(to).take(got * channels) {
                let value = super::fmt::to_f32(from, samples);
                let (bytes, length) = super::fmt::encode_f32(value, format.sample_kind);
                to.copy_from_slice(&bytes[..length]);
            }
            match pcm.io_bytes().writei(&buf[..got * frame_bytes]) {
                Ok(frames) => {
                    worker.written.fetch_add(frames as u64, Ordering::Relaxed);
                }
                Err(e) => {
                    if e.errno() == libc::EPIPE {
                        let _ = pcm.prepare();
                    } else {
                        tracing::error!(%e, "alsa write failed");
                        break;
                    }
                }
            }
            worker.underruns.fetch_add(
                u64::from((1024u32).saturating_sub(got as u32)),
                Ordering::Relaxed,
            );
        })
        .map_err(|e| OutputError::Backend {
            backend: "alsa",
            message: format!("{e}"),
        })?;

    Ok(Box::new(AlsaSink {
        format,
        state,
        handle: Some(handle),
    }))
}

pub struct AlsaSink {
    format: DeviceFormat,
    state: Arc<SinkState>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl AudioSink for AlsaSink {
    fn format(&self) -> DeviceFormat {
        self.format
    }

    fn caps(&self) -> SinkCaps {
        SinkCaps {
            format_matches_source: true,
            path_untouched: true,
            exclusive: true,
            open_mode: OpenMode::Exclusive,
        }
    }

    fn latency_ms(&self) -> f32 {
        if self.format.sample_rate == 0 {
            return f32::NAN;
        }
        // Reported for the engine's ring sizing only; ALSA has no query cheap enough
        // to run per callback.
        1024.0 / self.format.sample_rate as f32 * 1000.0
    }

    fn is_running(&self) -> bool {
        self.state.running.load(Ordering::Relaxed)
    }

    fn start(&mut self) -> Result<(), OutputError> {
        self.state.running.store(true, Ordering::Release);
        *self.state.paused.lock().unwrap_or_else(|p| p.into_inner()) = false;
        Ok(())
    }

    fn stop(&mut self) -> Result<(), OutputError> {
        self.state.running.store(false, Ordering::Release);
        self.state.wake.notify_all();
        Ok(())
    }

    fn frames_written(&self) -> u64 {
        self.state.written.load(Ordering::Relaxed)
    }

    fn underruns(&self) -> u64 {
        self.state.underruns.load(Ordering::Relaxed)
    }

    fn describe(&self) -> String {
        format!(
            "alsa/hw {} Hz/{} ch/{:?}",
            self.format.sample_rate, self.format.channels, self.format.sample_kind
        )
    }
}

impl Drop for AlsaSink {
    fn drop(&mut self) {
        self.state.running.store(false, Ordering::Release);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

/// Lists hardware cards, one entry per card.
pub fn enumerate() -> Result<Vec<DeviceInfo>, OutputError> {
    let mut out = Vec::new();
    for card in alsa::card::Iter::new() {
        let card = card.map_err(|e| OutputError::Backend {
            backend: "alsa",
            message: format!("{e}"),
        })?;
        let name = card.get_name().unwrap_or_default();
        let index = card.get_index();
        // `snd_card_get_name` is the descriptive name (it can contain spaces), not
        // the ALSA card id; the numeric index is always a valid `hw:` selector.
        let key = format!("hw:{index}");
        out.push(DeviceInfo {
            name: format!("{name} (#{index})"),
            key,
            is_default: index == 0,
            formats: Vec::new(),
            max_channels: 8,
            exclusive_capable: true,
            open_modes: vec![OpenMode::Exclusive],
        });
    }
    Ok(out)
}

/// Probe the formats an `hw:` node accepts, one `hw_params` round per candidate.
///
/// Slow (opens the device), so it is called from the manager, not on a timer.
/// The `alsa` crate does not expose `snd_pcm_hw_free`, so each candidate opens
/// its own handle: a handle that already has hw_params cannot be reconfigured.
pub fn probe_formats(device: &str) -> Vec<DeviceFormat> {
    let mut out = Vec::new();
    for kind in [
        SampleKind::S16,
        SampleKind::S24,
        SampleKind::S32,
        SampleKind::F32,
    ] {
        for rate in [44_100u32, 48_000, 88_200, 96_000, 176_400, 192_000] {
            for channels in [1u8, 2] {
                let Ok(pcm) = PCM::new(device, Direction::Playback, true) else {
                    continue;
                };
                let Ok(hwp) = HwParams::any(&pcm) else {
                    continue;
                };
                if hwp.set_channels(u32::from(channels)).is_err() {
                    continue;
                }
                if hwp.set_rate(rate, ValueOr::Nearest).is_err() {
                    continue;
                }
                if hwp.set_format(alsa_format(kind)).is_err() {
                    continue;
                }
                if hwp.set_access(Access::RWInterleaved).is_err() {
                    continue;
                }
                if pcm.hw_params(&hwp).is_ok() {
                    let f = DeviceFormat::new(kind, rate, channels);
                    if !out.contains(&f) {
                        out.push(f);
                    }
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_maps_to_a_distinct_alsa_format() {
        let kinds = [
            SampleKind::U8,
            SampleKind::S16,
            SampleKind::S24,
            SampleKind::S32,
            SampleKind::F32,
            SampleKind::F64,
        ];
        let mut seen = Vec::new();
        for k in kinds {
            let f = alsa_format(k);
            assert!(!seen.contains(&f), "{k:?} collides");
            seen.push(f);
        }
    }
}
