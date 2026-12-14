//! Development probe for streaming seek.
//!
//! `cargo run -p am-applemusic --example stream_seek -- <song-id> <seconds>`

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use am_applemusic::{AppleTrackSource, FpsKeySource, KeySource, SessionStore};
use am_audio::TrackSource;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let id = std::env::args().nth(1).expect("song id");
    let target: f64 = std::env::args()
        .nth(2)
        .and_then(|value| value.parse().ok())
        .unwrap_or(45.0);
    let data =
        PathBuf::from(std::env::var("APPDATA")?).join("apple-music-rust/AppleMusicRust/data");
    let store = SessionStore::new(data.join("session.json"));
    let session = store.load().expect("login first");
    let device =
        am_auth::adi::State::from_json(&std::fs::read_to_string(data.join("store_device.json"))?)?;
    let client = am_applemusic::AppleClient::new(am_applemusic::ClientConfig {
        storefront: am_core::Storefront::new(
            session.storefront.clone().unwrap_or_else(|| "it".into()),
        ),
        ..Default::default()
    })?;
    client.set_credentials(session.credentials());
    client.sign_in().await?;
    let keys: Arc<dyn KeySource> = Arc::new(FpsKeySource::new(
        client.http_client(),
        device,
        store,
        data.join("fps_cert.der"),
    ));
    let source = AppleTrackSource::open(&client, &id, keys, None, true, None).await?;
    tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
        let mut source = source;
        let mut buffer = vec![0u8; 64 * 1024];
        let first = TrackSource::read(&mut source, &mut buffer)?;
        println!("before seek: {first} bytes");
        source.seek(Duration::from_secs_f64(target))?;
        println!("seek to {target}s done");
        let mut total = 0usize;
        while total < 64 * 1024 * 4 {
            let read = TrackSource::read(&mut source, &mut buffer)?;
            if read == 0 {
                break;
            }
            total += read;
        }
        println!(
            "after seek: {total} bytes, quality {:?}",
            TrackSource::quality(&source)
        );
        Ok(())
    })
    .await??;
    Ok(())
}
