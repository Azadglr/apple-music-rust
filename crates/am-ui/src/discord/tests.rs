use super::*;
use am_core::{Artwork, Id};

fn track(id: &str) -> Track {
    Track {
        id: Id::new(id),
        title: "Song 🎧".into(),
        artist: "Someone".into(),
        album: "An album".into(),
        album_id: None,
        artist_id: None,
        artwork: Some(Artwork {
            url_template: "https://is1-ssl.mzstatic.com/image/thumb/Music/example/{w}x{h}bb.jpg"
                .into(),
            width: None,
            height: None,
        }),
        duration_ms: Some(180_000),
        disc_number: None,
        track_number: None,
        qualities: vec![],
        has_lyrics: false,
        is_favourite: false,
        info: Default::default(),
    }
}

#[test]
fn only_a_public_application_id_is_accepted() {
    assert!(valid_id("123456789012345678"));
    for invalid in [
        "",
        "0",
        "000000000000000000",
        "1234567890123456X",
        "18446744073709551616",
        "x:123456789012345678",
    ] {
        assert!(!valid_id(invalid));
    }
}

#[test]
fn listening_payload_is_configurable_and_truncates_on_character_boundaries() {
    let mut config = DiscordConfig::default();
    let mut song = track("1234");
    let data = activity(&song, &config, "de", false, Some((1200, 1800)));
    assert_eq!(data["type"], 2);
    assert_eq!(data["status_display_type"], 2);
    assert_eq!(data["details"], "Song 🎧");
    assert_eq!(data["state"], "Someone");
    assert_eq!(data["timestamps"]["end"], 1800);
    assert_eq!(
        data["buttons"][0]["url"],
        "https://music.apple.com/de/song/1234"
    );
    assert!(data["assets"]["large_image"]
        .as_str()
        .unwrap()
        .ends_with("512x512bb.jpg"));
    config.display = DiscordDisplay::Artist;
    config.artwork = false;
    config.link = false;
    config.progress = false;
    song.title = "𝄞".repeat(135);
    let data = activity(&song, &config, "de", false, Some((10, 11)));
    assert_eq!(data["details"].as_str().unwrap().chars().count(), 128);
    assert_eq!(data["status_display_type"], 1);
    for key in ["assets", "timestamps", "buttons"] {
        assert!(data.get(key).is_none());
    }
}

#[test]
fn library_identifiers_and_nonpublic_images_never_leave_the_player() {
    let mut song = track("i.private");
    for src in [
        "file:C:/Music/cover.jpg",
        "https://example.org/image/thumb/1.jpg",
        "https://is1.mzstatic.com.example.org/image/thumb/1.jpg",
        "https://is1.mzstatic.com/image/thumb/a.jpg?signature=private",
        "https://is1.mzstatic.com/image/thumb/a.jpg#private",
        "https://store-023.blobstore.apple.com/picture",
        "http://is1.mzstatic.com/image/thumb/1.jpg",
    ] {
        song.artwork.as_mut().unwrap().url_template = src.into();
        let json = activity(&song, &DiscordConfig::default(), "us", true, Some((1, 2)));
        assert!(json.get("buttons").is_none() && json.get("assets").is_none());
        assert!(json.get("timestamps").is_none());
        assert!(!json.to_string().contains("private"));
    }
}

#[test]
fn restoring_paused_does_not_publish_and_pauses_expire() {
    let mut clock = Clock::default();
    let now = Instant::now();
    assert!(!clock.visible("a", false, DiscordPause::Extended, now));
    assert!(clock.visible("a", true, DiscordPause::Brief, now));
    assert!(clock.visible("a", false, DiscordPause::Brief, now));
    assert!(!clock.visible(
        "a",
        false,
        DiscordPause::Brief,
        now + Duration::from_secs(30)
    ));
    assert!(clock.visible("a", true, DiscordPause::Hide, now));
    assert!(!clock.visible("a", false, DiscordPause::Hide, now));
    assert!(!clock.visible("b", false, DiscordPause::Extended, now));
}

#[test]
fn timestamps_are_stable_until_a_seek_or_a_speed_change() {
    let mut clock = Clock::default();
    let t = 1_800_000_000_000;
    let baseline = clock.timeline(10_000, 60_000, 1.0, t);
    assert_eq!(baseline, Some((t - 10_000, t + 50_000)));
    for ms in 0..10_000 {
        assert_eq!(
            clock.timeline(10_000 + ms, 60_000, 1.0, t + ms as i64 + 300),
            baseline
        );
    }
    assert_eq!(
        clock.timeline(50_000, 60_000, 1.0, t),
        Some((t - 50_000, t + 10_000))
    );
    assert_eq!(
        clock.timeline(50_000, 60_000, 0.5, t),
        Some((t - 100_000, t + 20_000))
    );
    assert_eq!(clock.timeline(0, 0, 1.0, t), None);
    assert_eq!(clock.timeline(10, 100, 0.0, t), None);
}

#[tokio::test]
async fn off_does_not_start_a_worker_and_private_sources_are_ineligible() {
    let services = crate::glass::preview_tests::services().await;
    let (mut app, _) = App::new(services.clone());
    let mut presence = Presence::default();
    let (tx, _) = tokio::sync::mpsc::unbounded_channel();
    for _ in 0..100 {
        presence.sync(&app, &tx);
    }
    assert!(presence.worker.is_none());
    *services.apple.write() = Some(std::sync::Arc::new(
        am_applemusic::AppleClient::new(Default::default()).unwrap(),
    ));
    app.trust_library();
    app.now = Some(track("123"));
    app.transport = Transport::Playing;
    assert!(eligible(&app).is_none());
    app.path.source = Some(am_core::SourceQuality::new(
        am_core::Codec::Pcm,
        am_core::SampleKind::S16,
        48_000,
        am_core::ChannelLayout::Stereo,
    ));
    app.position_ms = 500;
    assert!(eligible(&app).is_some());
    for id in ["local:3", "ra.live"] {
        app.now = Some(track(id));
        assert!(eligible(&app).is_none());
    }
    app.now = Some(track("123"));
    app.transport = Transport::Ended;
    assert!(eligible(&app).is_none());
    services.engine.shutdown();
}
