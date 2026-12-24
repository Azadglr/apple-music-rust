//! Asks for songs in every format and decodes a few seconds of each.
//!
//! `cargo run -p am-applemusic --example formats_probe -- <song-id>...`

use std::path::PathBuf;
use std::sync::Arc;

use am_applemusic::{AppleTrackSource, FpsKeySource, KeySource, SessionStore};
use am_audio::TrackSource;
use am_core::{AudioFormat, SampleKind};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let data =
        PathBuf::from(std::env::var("APPDATA")?).join("apple-music-rust/AppleMusicRust/data");
    let store = SessionStore::new(data.join("session.json"));
    let session = store.load().expect("login first");
    let client = am_applemusic::AppleClient::new(am_applemusic::ClientConfig {
        storefront: am_core::Storefront::new(
            session.storefront.clone().unwrap_or_else(|| "it".into()),
        ),
        ..Default::default()
    })?;
    client.set_credentials(session.credentials());
    let keys: Arc<dyn KeySource> = Arc::new(FpsKeySource::new(
        client.http_client(),
        store,
        data.join("fps_cert.der"),
    ));
    for id in std::env::args().skip(1) {
        if am_applemusic::radio::is_radio(&id) {
            let format = AudioFormat::Normal;
            let open =
                AppleTrackSource::open(&client, &id, keys.clone(), None, format, None, None).await;
            match open {
                Err(error) => println!("{id}: ERROR {error}"),
                Ok(source) => {
                    let length = TrackSource::duration(&source);
                    let sound = tokio::task::spawn_blocking(move || measure(source)).await?;
                    println!("{id}: {length:?} -> {sound}");
                }
            }
            continue;
        }
        let song = client.song(&id).await?.attributes;
        println!("== {} - {}", song.name, song.artist_name);
        let Some(master) = song.extended_asset_urls.and_then(|urls| urls.enhanced_hls) else {
            println!("   no manifest");
            continue;
        };
        let text = client
            .http_client()
            .get(&master)
            .send()
            .await?
            .text()
            .await?;
        let master = am_applemusic::manifest::parse_master(&text);
        let groups: Vec<_> = master.renditions.iter().map(|r| &r.group_id).collect();
        println!("   {groups:?}");
        for format in [
            AudioFormat::Normal,
            AudioFormat::Lossless,
            AudioFormat::HiRes,
            AudioFormat::Dolby,
        ] {
            let chosen = am_applemusic::manifest::select_rendition(&master, format);
            let group = chosen.map(|r| r.group_id.clone()).unwrap_or_default();
            let open =
                AppleTrackSource::open(&client, &id, keys.clone(), None, format, None, None).await;
            let result = match open {
                Err(error) => format!("ERROR {error}"),
                Ok(source) => tokio::task::spawn_blocking(move || measure(source)).await?,
            };
            println!("   {format:?}: {group} -> {result}");
        }
    }
    Ok(())
}

/// How much to decode; a live channel gives no more than it has sent.
fn seconds() -> usize {
    let given = std::env::var("SECONDS_TO_DECODE").ok();
    given.and_then(|text| text.parse().ok()).unwrap_or(20)
}

/// Seconds decoded and how loud they are: noise at full scale is a wrong key.
fn measure(mut source: AppleTrackSource) -> String {
    let quality = TrackSource::quality(&source);
    let frame = quality.sample_kind.bytes() * usize::from(quality.channels.count());
    let wanted = quality.sample_rate as usize * frame * seconds();
    let mut data = Vec::new();
    let mut buffer = vec![0u8; 64 * 1024];
    while data.len() < wanted {
        match source.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => data.extend_from_slice(&buffer[..read]),
            Err(error) => return format!("ERROR {error}"),
        }
    }
    let samples: Vec<f64> = data
        .chunks_exact(quality.sample_kind.bytes())
        .map(|b| match quality.sample_kind {
            SampleKind::S16 => f64::from(i16::from_le_bytes([b[0], b[1]])) / 32_768.0,
            SampleKind::S24 => {
                f64::from(i32::from_le_bytes([0, b[0], b[1], b[2]])) / 2_147_483_648.0
            }
            SampleKind::F32 => f64::from(f32::from_le_bytes([b[0], b[1], b[2], b[3]])),
            SampleKind::S32 => {
                f64::from(i32::from_le_bytes([b[0], b[1], b[2], b[3]])) / 2_147_483_648.0
            }
            _ => 0.0,
        })
        .collect();
    let rms = (samples.iter().map(|s| s * s).sum::<f64>() / samples.len().max(1) as f64).sqrt();
    format!(
        "{:.1}s, {} Hz {:?}, rms {:.1} dB",
        data.len() as f64 / (quality.sample_rate as usize * frame) as f64,
        quality.sample_rate,
        quality.sample_kind,
        20.0 * rms.max(1e-9).log10()
    )
}
