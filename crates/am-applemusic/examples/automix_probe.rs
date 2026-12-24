//! Mixes real songs of the catalogue and writes the passages as WAV files.
//!
//! `cargo run --release -p am-applemusic --example automix_probe -- <folder> <song-id> <song-id> …`

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use am_applemusic::{AppleClient, AppleTrackSource, FpsKeySource, KeySource, SessionStore};
use am_audio::{BlendRequest, MixLength, MixRequest};
use am_core::AudioFormat;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let folder = PathBuf::from(args.next().expect("folder"));
    let ids: Vec<String> = args.collect();
    let data =
        PathBuf::from(std::env::var("APPDATA")?).join("apple-music-rust/AppleMusicRust/data");
    let store = SessionStore::new(data.join("session.json"));
    let session = store.load().expect("login first");
    let storefront = session.storefront.clone().unwrap_or_else(|| "it".into());
    let client = Arc::new(AppleClient::new(am_applemusic::ClientConfig {
        storefront: am_core::Storefront::new(storefront),
        ..Default::default()
    })?);
    client.set_credentials(session.credentials());
    client.sign_in().await?;
    let certificate = data.join("fps_cert.der");
    let keys: Arc<dyn KeySource> =
        Arc::new(FpsKeySource::new(client.http_client(), store, certificate));
    let format = match std::env::var("AM_FORMAT").as_deref() {
        Ok("normal") => AudioFormat::Normal,
        Ok("lossless") => AudioFormat::Lossless,
        _ => AudioFormat::default(),
    };
    let length = match std::env::var("AM_LENGTH").as_deref() {
        Ok("short") => MixLength::Short,
        Ok("long") => MixLength::Long,
        _ => MixLength::Medium,
    };
    let open = |id: String, format: AudioFormat| {
        let (client, keys) = (client.clone(), keys.clone());
        async move { AppleTrackSource::open(&client, &id, keys, None, format, None, None).await }
    };
    let mut known = Vec::new();
    for id in &ids {
        let started = Instant::now();
        let source = Box::new(open(id.clone(), AudioFormat::Normal).await?);
        let shape = tokio::task::spawn_blocking(move || am_audio::study(source)).await??;
        let words = match client.lyrics(id).await.ok().and_then(|body| body.ttml) {
            Some(ttml) => am_applemusic::lyrics::sung(&am_applemusic::lyrics::parse_ttml(&ttml)),
            None => Vec::new(),
        };
        println!("{id}: studied in {:?}", started.elapsed());
        known.push((Arc::new(shape), words));
    }
    let mut last = None;
    for (index, pair) in ids.windows(2).enumerate() {
        let (old, new) = (&known[index], &known[index + 1]);
        let words = |words: &'_ Vec<(f64, f64)>| (!words.is_empty()).then(|| words.clone());
        let (old_words, new_words) = (words(&old.1), words(&new.1));
        let request = MixRequest {
            current: &old.0,
            next: &new.0,
            current_words: old_words.as_deref(),
            next_words: new_words.as_deref(),
            earliest: 0.0,
            untouched: false,
            length,
            last,
        };
        println!("{} -> {}", pair[0], pair[1]);
        let Some((mix, score)) = am_audio::plan(&request) else {
            println!("   none");
            continue;
        };
        last = Some(mix.style);
        let started = Instant::now();
        let (current, next) = (
            open(pair[0].clone(), format).await?,
            open(pair[1].clone(), format).await?,
        );
        let shapes = [old.0.clone(), new.0.clone()];
        let name = folder.join(format!("mix-{index}.wav"));
        let made = tokio::task::spawn_blocking(move || {
            am_audio::blend(BlendRequest {
                current: Box::new(current),
                next: Box::new(next),
                shapes,
                mix,
                score,
            })
        })
        .await??;
        let Some(made) = made else {
            println!("   the next song is too short");
            continue;
        };
        println!("   {:?} in {:?}", made.mix, started.elapsed());
        let seconds = made.mix.length + 15.0;
        tokio::task::spawn_blocking(move || made.write_wav(&name, seconds)).await??;
    }
    Ok(())
}
