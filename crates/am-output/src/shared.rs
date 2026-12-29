//! `cpal`-backed shared-mode stream.
//!
//! Shared mode is the portable default: it cooperates with the OS mixer, which
//! also means the OS may resample and re-quantise. That is why the engine treats a
//! shared sink as "not bit-perfect" regardless of matching formats.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use am_core::SampleKind;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};

use super::{
    AudioSink, DeviceFormat, DeviceInfo, OpenMode, OpenRequest, OutputError, Packer, SinkCaps,
};

/// `cpal` cannot express 24-bit samples, so they are carried in the next size up
/// with the value left-shifted to the most significant bits.
pub fn container_kind(kind: SampleKind) -> SampleKind {
    match kind {
        SampleKind::S24 => SampleKind::S32,
        other => other,
    }
}

fn err_cb(err: cpal::StreamError) {
    tracing::error!(%err, "cpal stream error");
}

/// Writes `src` (in `kind`) into `dst` (a different sample type).
pub fn write_converted<T>(src: &[u8], kind: SampleKind, dst: &mut [T], gain: f32)
where
    T: SizedSample + FromSample<f32>,
{
    let width = kind.bytes();
    for (slot, chunk) in dst.iter_mut().zip(src.chunks_exact(width)) {
        *slot = T::from_sample(super::fmt::to_f32(chunk, kind) * gain);
    }
}

/// Builds a typed stream whose sample type is chosen by `T`.
#[allow(clippy::too_many_arguments)]
fn build_stream<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    source_kind: SampleKind,
    frames: Arc<AtomicU64>,
    underruns: Arc<AtomicU64>,
    running: Arc<AtomicBool>,
    volume: Arc<std::sync::atomic::AtomicU32>,
    mut packer: Box<dyn Packer>,
) -> Result<cpal::Stream, OutputError>
where
    T: SizedSample + FromSample<f32>,
{
    let f_cb = frames.clone();
    let u_cb = underruns.clone();
    let r_cb = running.clone();
    let v_cb = volume.clone();
    let sample_bytes = source_kind.bytes();
    let channels = usize::from(config.channels);
    let frame_bytes = sample_bytes * channels;
    // Reused across callbacks: allocating in the audio callback can cause dropouts.
    let mut scratch = Vec::<u8>::new();

    let stream = device
        .build_output_stream::<T, _, _>(
            config,
            move |data: &mut [T], _info| {
                // The packer always speaks the source format; convert to the
                // device sample type only on this final hop.
                // `data` is interleaved samples, so the frame count needs dividing.
                let frames = data.len() / channels.max(1);
                let bytes = frames * frame_bytes;
                if scratch.len() < bytes {
                    scratch.resize(bytes, 0);
                }
                let got = packer.fill(&mut scratch[..bytes], frames);
                if got < frames {
                    u_cb.fetch_add((frames - got) as u64, Ordering::Relaxed);
                }
                let gain = f32::from_bits(v_cb.load(Ordering::Relaxed));
                write_converted(&scratch[..got * frame_bytes], source_kind, data, gain);
                // Silence the frames the packer could not supply.
                for slot in data.iter_mut().skip(got * channels) {
                    *slot = T::from_sample(0.0f32);
                }
                f_cb.fetch_add(got as u64, Ordering::Relaxed);
                let _ = &r_cb;
            },
            err_cb,
            None,
        )
        .map_err(|e| OutputError::Backend {
            backend: "cpal",
            message: e.to_string(),
        })?;
    Ok(stream)
}

/// Opens a shared stream.
///
/// The requested format is used verbatim when the device supports it; otherwise the
/// device default is used and reported back through [`AudioSink::format`].
pub fn open(
    request: &OpenRequest,
    packer: Box<dyn Packer>,
) -> Result<Box<dyn AudioSink>, OutputError> {
    let host = cpal::default_host();
    let device = match &request.device {
        None => host.default_output_device().ok_or(OutputError::NoDevice)?,
        Some(key) => {
            let wanted = key.clone();
            host.output_devices()
                .map_err(|e| OutputError::Backend {
                    backend: "cpal",
                    message: e.to_string(),
                })?
                .find(|d| device_key(d).is_ok_and(|k| k == wanted))
                .ok_or(OutputError::DeviceNotFound(key.clone()))?
        }
    };

    let source_kind = request.samples;
    let chosen_kind = container_kind(request.format.sample_kind);

    let wanted = cpal::StreamConfig {
        channels: u16::from(request.format.channels),
        sample_rate: cpal::SampleRate(request.format.sample_rate),
        buffer_size: cpal::BufferSize::Fixed(request.buffer_frames),
    };
    let honoured = device
        .supported_output_configs()
        .map(|mut cfgs| {
            cfgs.any(|range| {
                u32::from(range.channels()) == u32::from(request.format.channels)
                    && range.min_sample_rate().0 <= request.format.sample_rate
                    && range.max_sample_rate().0 >= request.format.sample_rate
                    && format_kind(range.sample_format()) == chosen_kind
            })
        })
        .unwrap_or(false);

    let (config, device_format) = if honoured {
        (wanted, request.format)
    } else {
        let default = device
            .default_output_config()
            .map_err(|e| OutputError::Backend {
                backend: "cpal",
                message: e.to_string(),
            })?;
        let cfg = default.config();
        (
            cpal::StreamConfig {
                buffer_size: cpal::BufferSize::Fixed(request.buffer_frames),
                ..cfg
            },
            DeviceFormat::new(
                format_kind(default.sample_format()),
                default.sample_rate().0,
                default.channels() as u8,
            ),
        )
    };

    let frames = Arc::new(AtomicU64::new(0));
    let underruns = Arc::new(AtomicU64::new(0));
    let running = Arc::new(AtomicBool::new(true));

    let stream = match device_format.sample_kind {
        SampleKind::U8 => build_stream::<u8>(
            &device,
            &config,
            source_kind,
            frames.clone(),
            underruns.clone(),
            running.clone(),
            request.volume.clone(),
            packer,
        )?,
        SampleKind::S16 => build_stream::<i16>(
            &device,
            &config,
            source_kind,
            frames.clone(),
            underruns.clone(),
            running.clone(),
            request.volume.clone(),
            packer,
        )?,
        SampleKind::S24 | SampleKind::S32 => build_stream::<i32>(
            &device,
            &config,
            source_kind,
            frames.clone(),
            underruns.clone(),
            running.clone(),
            request.volume.clone(),
            packer,
        )?,
        SampleKind::F32 => build_stream::<f32>(
            &device,
            &config,
            source_kind,
            frames.clone(),
            underruns.clone(),
            running.clone(),
            request.volume.clone(),
            packer,
        )?,
        SampleKind::F64 => build_stream::<f64>(
            &device,
            &config,
            source_kind,
            frames.clone(),
            underruns.clone(),
            running.clone(),
            request.volume.clone(),
            packer,
        )?,
    };
    stream.play().map_err(|e| OutputError::Backend {
        backend: "cpal",
        message: e.to_string(),
    })?;

    Ok(Box::new(CpalSink {
        device_format,
        buffer_frames: request.buffer_frames,
        stream,
        frames,
        underruns,
        running,
    }))
}

/// A stable key for a device, so settings survive restarts.
pub fn device_key(device: &cpal::Device) -> Result<String, OutputError> {
    device.name().map_err(|e| OutputError::Backend {
        backend: "cpal",
        message: e.to_string(),
    })
}

fn format_kind(f: cpal::SampleFormat) -> SampleKind {
    match f {
        cpal::SampleFormat::U8 => SampleKind::U8,
        cpal::SampleFormat::I16 => SampleKind::S16,
        cpal::SampleFormat::I32 => SampleKind::S32,
        cpal::SampleFormat::F32 => SampleKind::F32,
        cpal::SampleFormat::F64 => SampleKind::F64,
        cpal::SampleFormat::I8 => SampleKind::U8,
        cpal::SampleFormat::U16 => SampleKind::S16,
        cpal::SampleFormat::U32 => SampleKind::S32,
        _ => SampleKind::S16,
    }
}

/// Lists shared-mode devices.
pub fn enumerate() -> Result<Vec<DeviceInfo>, OutputError> {
    let host = cpal::default_host();
    let default_key = host
        .default_output_device()
        .and_then(|d| device_key(&d).ok());
    let devices = host.output_devices().map_err(|e| OutputError::Backend {
        backend: "cpal",
        message: e.to_string(),
    })?;

    let mut out = Vec::new();
    for device in devices {
        let Ok(key) = device_key(&device) else {
            continue;
        };
        let formats = device
            .supported_output_configs()
            .map(|cfgs| {
                cfgs.map(|range| {
                    let max_rate = range.max_sample_rate().0;
                    DeviceFormat::new(
                        format_kind(range.sample_format()),
                        max_rate,
                        range.channels() as u8,
                    )
                })
                .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let max_channels = device
            .supported_output_configs()
            .map(|cfg| cfg.map(|c| c.channels()).max().unwrap_or(2))
            .unwrap_or(2) as u8;
        out.push(DeviceInfo {
            is_default: default_key.as_deref() == Some(key.as_str()),
            name: key.clone(),
            formats,
            max_channels,
            exclusive_capable: false,
            open_modes: vec![OpenMode::Shared],
            key,
        });
    }
    Ok(out)
}

pub struct CpalSink {
    pub(crate) device_format: DeviceFormat,
    pub(crate) buffer_frames: u32,
    pub(crate) stream: cpal::Stream,
    pub(crate) frames: Arc<AtomicU64>,
    pub(crate) underruns: Arc<AtomicU64>,
    pub(crate) running: Arc<AtomicBool>,
}

// SAFETY: `cpal::Stream` is a handle to a thread plus raw pointers; it is created,
// used and dropped on the engine thread.
unsafe impl Send for CpalSink {}

impl AudioSink for CpalSink {
    fn format(&self) -> DeviceFormat {
        self.device_format
    }

    fn caps(&self) -> SinkCaps {
        SinkCaps {
            format_matches_source: false,
            path_untouched: false,
            exclusive: false,
            open_mode: OpenMode::Shared,
        }
    }

    fn latency_ms(&self) -> f32 {
        if self.device_format.sample_rate == 0 {
            return f32::NAN;
        }
        self.buffer_frames as f32 / self.device_format.sample_rate as f32 * 1000.0
    }

    fn is_running(&self) -> bool {
        self.running.load(Ordering::Relaxed)
    }

    fn start(&mut self) -> Result<(), OutputError> {
        self.stream.play().map_err(|e| OutputError::Backend {
            backend: "cpal",
            message: e.to_string(),
        })?;
        self.running.store(true, Ordering::Relaxed);
        Ok(())
    }

    fn stop(&mut self) -> Result<(), OutputError> {
        self.stream.pause().map_err(|e| OutputError::Backend {
            backend: "cpal",
            message: e.to_string(),
        })?;
        self.running.store(false, Ordering::Relaxed);
        Ok(())
    }

    fn frames_written(&self) -> u64 {
        self.frames.load(Ordering::Relaxed)
    }

    fn underruns(&self) -> u64 {
        self.underruns.load(Ordering::Relaxed)
    }

    fn describe(&self) -> String {
        format!(
            "cpal/shared {} Hz/{} ch/{}",
            self.device_format.sample_rate,
            self.device_format.channels,
            self.device_format.sample_kind.as_str()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversion_applies_the_gain() {
        let source = [0x00u8, 0x40, 0x00, 0xc0];
        let mut out = [0f32; 2];
        write_converted(&source, SampleKind::S16, &mut out, 0.5);
        assert!((out[0] - 0.25).abs() < 1e-4, "{}", out[0]);
        assert!((out[1] + 0.25).abs() < 1e-4, "{}", out[1]);
    }

    #[test]
    fn s24_is_carried_as_s32() {
        assert_eq!(container_kind(SampleKind::S24), SampleKind::S32);
        assert_eq!(container_kind(SampleKind::S16), SampleKind::S16);
    }
}
