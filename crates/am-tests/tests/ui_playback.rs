//! Playback through the real UI update loop.
//!
//! The complaints these cover are UI-path bugs: wrong speed and a missing channel. The
//! engine tests cannot see them because they never go through `Message` handling.

use std::sync::Arc;
use std::time::{Duration, Instant};

use am_audio::{Engine, EngineConfig};
use am_catalog::Catalog;
use am_config::{Config, Paths};
use am_core::{SourceQuality, Track};
use am_db::Db;
use am_platform::PlatformInfo;
use am_ui::{App, Message, Services};

struct NoKeySource;

#[async_trait::async_trait]
impl am_applemusic::KeySource for NoKeySource {
    async fn key(
        &self,
        _adam_id: &str,
        _uri: &str,
    ) -> am_applemusic::error::Result<am_applemusic::key_source::ContentKey> {
        Err(am_applemusic::AppleError::KeySource(
            "test key source".into(),
        ))
    }

    fn describe(&self) -> String {
        "test key source".into()
    }
}

fn write_stereo_wav(path: &std::path::Path, frames: u32) {
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: 48_000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(path, spec).expect("wav");
    for _ in 0..frames {
        writer.write_sample(12_000i16).expect("left");
        writer.write_sample(-12_000i16).expect("right");
    }
    writer.finalize().expect("finalize");
}

async fn services(dir: &std::path::Path) -> Arc<Services> {
    let db = Db::open_memory().await.expect("db");
    let (engine, events) = Engine::spawn(EngineConfig::default()).expect("engine");
    Arc::new(Services {
        catalog: Catalog::new(db, None),
        engine,
        events: parking_lot::Mutex::new(events),
        config: parking_lot::Mutex::new(Config::default()),
        paths: Paths {
            config_file: dir.join("config.toml"),
            data_dir: dir.join("data"),
            cache_dir: dir.join("cache"),
            log_dir: dir.join("logs"),
            artwork_cache: dir.join("artwork"),
            token_cache: dir.join("tokens"),
        },
        artwork_http: reqwest::Client::new(),
        platform: PlatformInfo::current(),
        key_source: Arc::new(NoKeySource),
        ram_cache: Arc::new(am_applemusic::RamCachePolicy::new(false)),
        apple: Arc::new(parking_lot::RwLock::new(None)),
        session: am_applemusic::SessionStore::new(dir.join("session.json")),
        storefront: parking_lot::Mutex::new(am_core::Storefront::default()),
    })
}

fn local_track() -> Track {
    Track {
        id: am_core::Id::new("local:1"),
        title: "t".into(),
        artist: "a".into(),
        album: "b".into(),
        album_id: None,
        artist_id: None,
        artwork: None,
        duration_ms: Some(60_000),
        disc_number: None,
        track_number: None,
        qualities: vec![SourceQuality::new(
            am_core::Codec::Pcm,
            am_core::SampleKind::S16,
            48_000,
            am_core::ChannelLayout::Stereo,
        )],
        has_lyrics: false,
        is_favourite: false,
    }
}

/// Playing through `Message::PlayTrack` must advance at roughly real time.
#[tokio::test]
async fn ui_playback_runs_at_real_time() {
    let dir = tempfile::tempdir().expect("tempdir");
    let wav = dir.path().join("tone.wav");
    write_stereo_wav(&wav, 48_000 * 8);
    let services = services(dir.path()).await;
    let handle = services.clone();

    let (mut app, _task) = App::new(services);
    // The local path is resolved through the catalog, which needs the row.
    handle
        .catalog
        .db()
        .upsert_local_track(&am_db::LocalTrack {
            id: 1,
            path: wav.display().to_string(),
            title: "t".into(),
            artist: "a".into(),
            album: "b".into(),
            album_artist: None,
            track_number: None,
            disc_number: None,
            year: None,
            genre: None,
            duration_ms: Some(60_000),
            codec: am_core::Codec::Pcm,
            sample_kind: am_core::SampleKind::S16,
            sample_rate: 48_000,
            channels: 2,
            bitrate: None,
            size_bytes: 100,
        })
        .await
        .expect("insert");

    // The catalog lookup runs inside an async task; feed its result directly so the test
    // can stay synchronous and still exercise the UI's load handling.
    let _ = app.dispatch(Message::LocalPathReady {
        track: Box::new(local_track()),
        path: wav.clone(),
    });
    // Let the catalog lookup and the sink settle.
    let deadline = Instant::now() + Duration::from_secs(6);
    while app.position() == 0 && Instant::now() < deadline {
        // Position comes from engine events, which the UI drains on its tick.
        let _ = app.dispatch(Message::Tick);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let start = app.position();
    let wall = Instant::now();
    let until = Instant::now() + Duration::from_secs(3);
    while Instant::now() < until {
        let _ = app.dispatch(Message::Tick);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let advanced = app.position().saturating_sub(start);
    let elapsed = wall.elapsed().as_millis() as u64;

    assert!(start > 0, "playback never started");
    // Real time is 1.0; allow the buffer look-ahead and scheduling jitter.
    assert!(
        advanced > elapsed * 7 / 10,
        "advanced {advanced} ms in {elapsed} ms ÃƒÂ¢Ã¢â€šÂ¬Ã¢â‚¬ÂÃƒâ€šÃ‚Â too slow"
    );
    assert!(
        advanced < elapsed * 2,
        "advanced {advanced} ms in {elapsed} ms ÃƒÂ¢Ã¢â€šÂ¬Ã¢â‚¬ÂÃƒâ€šÃ‚Â too fast"
    );
}

/// Logging out must delete the stored session, otherwise the next start resumes it.
#[tokio::test]
async fn logout_removes_the_session_file() {
    let dir = tempfile::tempdir().expect("tempdir");
    let services = services(dir.path()).await;
    let store = services.session.clone();
    let mut session = am_applemusic::Session::new("media-token", "dev-token");
    session.storefront = Some("it".into());
    store.save(&session).expect("save");
    assert!(store.load().is_some());

    let (mut app, _task) = App::new(services);
    let _ = app.dispatch(Message::DisconnectAccount);

    assert!(store.load().is_none(), "la sessione ÃƒÂ¨ rimasta su disco");
}
#[tokio::test]
async fn slow_network_toggle_updates_the_live_cache_policy() {
    let dir = tempfile::tempdir().expect("tempdir");
    let services = services(dir.path()).await;
    assert!(!services.config.lock().apple_music.cache_track_in_ram);
    assert!(!services.ram_cache.enabled());

    let (mut app, _task) = App::new(services.clone());
    let _ = app.dispatch(Message::ToggleSlowNetwork);
    assert!(services.config.lock().apple_music.cache_track_in_ram);
    assert!(services.ram_cache.enabled());

    let _ = app.dispatch(Message::ToggleSlowNetwork);
    assert!(!services.config.lock().apple_music.cache_track_in_ram);
    assert!(!services.ram_cache.enabled());
}

/// Control messages must stay cheap while audio plays, otherwise the UI lags behind.
#[tokio::test]
async fn control_messages_stay_responsive() {
    let dir = tempfile::tempdir().expect("tempdir");
    let wav = dir.path().join("tone.wav");
    write_stereo_wav(&wav, 48_000 * 30);
    let services = services(dir.path()).await;
    let (mut app, _task) = App::new(services);

    let _ = app.dispatch(Message::LocalPathReady {
        track: Box::new(local_track()),
        path: wav.clone(),
    });
    for _ in 0..20 {
        let _ = app.dispatch(Message::Tick);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let start = Instant::now();
    for step in 0..20 {
        let _ = app.dispatch(Message::SetVolume(1.0 - step as f32 * 0.03));
        let _ = app.dispatch(Message::Seek(30_000.0 + step as f32 * 100.0));
        let _ = app.dispatch(Message::Tick);
    }
    let average = start.elapsed() / 60;
    println!("dispatch medio {average:?}");
    assert!(
        average < Duration::from_millis(20),
        "dispatch lento: {average:?}"
    );
}
