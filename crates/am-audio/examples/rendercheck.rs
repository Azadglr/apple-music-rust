//! Renders a file through the engine's packer without a device, so the result can be
//! analysed offline (channels, level, length).
//!
//! `cargo run -p am-audio --example rendercheck -- <in.wav> <out.wav> [frames] [rate]`

use std::sync::Arc;

use am_audio::engine::{Deck, Mixer, MixerPacker};
use am_audio::source::FileTrackSource;
use am_output::Packer;
use parking_lot::Mutex;

fn main() -> anyhow::Result<()> {
    let input = std::env::args().nth(1).expect("input");
    let output = std::env::args().nth(2).expect("output");
    let frames: usize = std::env::args()
        .nth(3)
        .and_then(|v| v.parse().ok())
        .unwrap_or(192_000 * 3);
    let rate: u32 = std::env::args()
        .nth(4)
        .and_then(|v| v.parse().ok())
        .unwrap_or(192_000);

    // Lossless files carry no bit depth in a way the prober can trust, so hint it.
    let hinted = am_core::SourceQuality::new(
        am_core::Codec::Alac,
        am_core::SampleKind::S24,
        48_000,
        am_core::ChannelLayout::Stereo,
    );
    let source = if input.ends_with(".m4a") {
        FileTrackSource::open_with_hint(
            &input,
            Some(am_audio::source::SourceHint::from_quality(&hinted)),
        )?
    } else {
        FileTrackSource::open(&input)?
    };
    let source_quality = am_audio::TrackSource::quality(&source);
    let frame_bytes =
        usize::from(source_quality.channels.count()) * source_quality.sample_kind.bytes();
    let bits = u16::from(source_quality.sample_kind.bytes() as u8) * 8;
    let float = matches!(
        source_quality.sample_kind,
        am_core::SampleKind::F32 | am_core::SampleKind::F64
    );
    let deck = Deck::start(Box::new(source), 1 << 20);
    // Let the decoder prefill so the first reads are not empty.
    for _ in 0..600 {
        if deck.ring.len() > 200_000 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    println!("prefill: {} byte in ring", deck.ring.len());

    let mixer = Arc::new(Mutex::new(Mixer::new(1.0)));
    mixer.lock().a = Some(deck);
    let sink = am_output::DeviceFormat::new(am_core::SampleKind::F32, rate, 2);
    let (mut packer, _slot) = MixerPacker::new(mixer.clone(), sink);

    let spec = hound::WavSpec {
        channels: u16::from(source_quality.channels.count()),
        sample_rate: rate,
        bits_per_sample: bits,
        sample_format: if float {
            hound::SampleFormat::Float
        } else {
            hound::SampleFormat::Int
        },
    };
    let mut writer = hound::WavWriter::create(&output, spec)?;
    let mut buffer = vec![0u8; 1920 * 8];
    let mut total = 0usize;
    while total < frames {
        let want = (frames - total).min(1920);
        let produced = packer.fill(&mut buffer, want);
        // The packer emits the source sample kind, frame by frame.
        for frame in buffer[..produced * frame_bytes].chunks_exact(frame_bytes) {
            for sample in frame.chunks_exact(source_quality.sample_kind.bytes()) {
                match source_quality.sample_kind {
                    am_core::SampleKind::S16 => {
                        writer.write_sample(i16::from_le_bytes(sample.try_into()?))?
                    }
                    am_core::SampleKind::S24 => {
                        let raw = i32::from(sample[0])
                            | (i32::from(sample[1]) << 8)
                            | (i32::from(sample[2]) << 16);
                        writer.write_sample((raw << 8) >> 8)?
                    }
                    am_core::SampleKind::S32 => {
                        writer.write_sample(i32::from_le_bytes(sample.try_into()?))?
                    }
                    am_core::SampleKind::F32 => {
                        writer.write_sample(f32::from_le_bytes(sample.try_into()?))?
                    }
                    _ => writer.write_sample(i16::from(sample[0]))?,
                }
            }
        }
        total += produced;
        if produced < want {
            if produced == 0 && total > 0 && deck_finished(&mixer) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }
    writer.finalize()?;
    println!("scritti {total} frame a {rate} Hz");
    Ok(())
}

fn deck_finished(mixer: &Arc<Mutex<Mixer>>) -> bool {
    mixer
        .lock()
        .a
        .as_ref()
        .is_some_and(|deck| deck.ring.is_empty())
}
