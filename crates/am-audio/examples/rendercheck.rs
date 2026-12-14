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

    let source = FileTrackSource::open(&input)?;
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
        channels: 2,
        sample_rate: rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(&output, spec)?;
    let mut buffer = vec![0u8; 1920 * 8];
    let mut total = 0usize;
    while total < frames {
        let want = (frames - total).min(1920);
        let produced = packer.fill(&mut buffer, want);
        // 16 bit stereo: four bytes per frame, not the sink's eight.
        for frame in buffer[..produced * 4].chunks_exact(4) {
            // The packer emits the source sample kind (16 bit here), not the sink's.
            let left = i16::from_le_bytes(frame[0..2].try_into()?);
            let right = i16::from_le_bytes(frame[2..4].try_into()?);
            writer.write_sample(left)?;
            writer.write_sample(right)?;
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
