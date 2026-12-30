use super::*;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

fn keys() -> Keys {
    Keys {
        key: "a".repeat(32),
        secret: "b".repeat(32),
    }
}

fn track(ms: Option<u64>) -> am_core::Track {
    am_core::Track {
        id: am_core::Id::new("1234"),
        title: "Same Song".into(),
        artist: "Á & B".into(),
        album: "Shapes / Forms".into(),
        duration_ms: ms,
        track_number: Some(3),
        album_id: None,
        artist_id: None,
        artwork: None,
        disc_number: None,
        qualities: Vec::new(),
        has_lyrics: false,
        is_favourite: false,
        info: Default::default(),
    }
}

fn play(ms: Option<u64>) -> Play {
    let mut current = Play::default();
    current.song = Song::catalogue(&track(ms));
    current
}

fn connected(path: &Path) -> LastFm {
    let mut service = LastFm::load(path);
    service.profile = Some(Profile::new(keys(), "Example".into(), "session".into()));
    service
}

fn queued(n: u64) -> Scrobble {
    Scrobble {
        song: Song::catalogue(&track(Some(60_000))).unwrap(),
        start: n,
        station: true,
    }
}

#[test]
fn listening_starts_with_real_progress_and_only_counts_once() {
    let start = Instant::now();
    for (duration, threshold) in [(30_001, 15_001), (154_000, 77_000), (900_000, 240_000)] {
        let mut current = play(Some(duration));
        current.observe(0, start, 120);
        assert!(current.start.is_none());
        current.observe(
            threshold - 1,
            start + Duration::from_millis(threshold - 1),
            121,
        );
        assert!(current.scrobble(false).is_none());
        current.observe(threshold, start + Duration::from_millis(threshold), 122);
        let played = current.scrobble(false).expect("qualified");
        assert_eq!(played.start, 120);
        current.observe(duration, start + Duration::from_millis(duration), 800);
        assert!(current.scrobble(false).is_none());
    }
    for duration in [None, Some(0), Some(30_000)] {
        let mut current = play(duration);
        current.observe(0, start, 1);
        current.observe(30_000, start + Duration::from_secs(30), 30);
        assert!(current.scrobble(false).is_none());
    }
}

#[test]
fn paused_stalled_restored_and_skipped_time_never_counts() {
    let mut current = play(Some(100_000));
    let start = Instant::now();
    let observe = |play: &mut Play, seconds, position| {
        play.observe(
            position,
            start + Duration::from_secs(seconds),
            500 + seconds,
        )
    };
    observe(&mut current, 0, 51_000); // startup offset
    observe(&mut current, 20, 71_000);
    current.interrupt(); // pause
    observe(&mut current, 200, 71_000);
    observe(&mut current, 201, 95_000); // seek while a position was queued
    observe(&mut current, 211, 95_000); // stalled
    observe(&mut current, 212, 5_000); // seek backwards
    observe(&mut current, 241, 34_000);
    assert!(current.scrobble(false).is_none());
    observe(&mut current, 242, 35_000);
    assert_eq!(current.scrobble(true).unwrap().start, 500);
}

#[test]
fn disabled_by_default_and_local_tags_only() {
    let temp = tempfile::tempdir().unwrap();
    let mut service = LastFm::load(temp.path());
    service.prepared();
    let mut song = track(Some(120_000));
    for position in [0, 100, 200, 300] {
        service.position(Some(&song), position, None, false);
    }
    assert!(service.play.start.is_none());
    assert!(service.play.song.is_none());
    assert!(service.send_due(true).is_none());
    assert!(service.song_link(&song).is_none());
    assert_eq!(std::fs::read_dir(temp.path()).unwrap().count(), 0);

    service = connected(temp.path());
    service.prepared();
    for id in ["ra.123", "local:1"] {
        song.id = am_core::Id::new(id);
        for position in [0, 100, 200] {
            service.position(Some(&song), position, None, false);
        }
        assert!(service.play.start.is_none());
        assert!(service.song_link(&song).is_none());
    }
    let mut tags = am_meta::Tags {
        artist: Some("Artist".into()),
        ..Default::default()
    };
    assert!(Song::tagged(tags.clone()).is_none());
    tags.title = Some("From the tag".into());
    let song = Song::tagged(tags).unwrap();
    assert!(song.local && song.album.is_empty());
}

#[test]
fn skipping_one_play_does_not_skip_a_repeat_or_accept_stale_tags() {
    let temp = tempfile::tempdir().unwrap();
    let mut service = connected(temp.path());
    let song = track(Some(32_000));
    for index in 0..2 {
        service.new_song();
        service.position(Some(&song), 90_000, None, false);
        assert!(service.play.start.is_none());
        service.prepared();
        service.position(Some(&song), 0, None, false);
        service.position(Some(&song), 100, None, false);
        if index == 0 {
            drop(service.update(service.skip_action().unwrap()));
        } else {
            drop(service.update(Action::Skip(1)));
            drop(service.update(Action::Tags(1, None)));
        }
        for position in (200..=24_000).step_by(100) {
            service.position(Some(&song), position, None, false);
        }
        // Even a burst of tiny increments can't buy time on the wall clock.
        assert_eq!(service.profile.as_ref().unwrap().waiting(), 0);
        service.play.interrupt();
        service
            .play
            .observe(0, Instant::now() - Duration::from_secs(17), 1);
        service.position(Some(&song), 17_000, None, false);
        service.position(Some(&song), 17_100, None, false);
        assert_eq!(service.profile.as_ref().unwrap().waiting(), index);
    }
}

#[test]
fn private_file_survives_restart_and_disconnect_forgets_it() {
    let temp = tempfile::tempdir().unwrap();
    let mut service = connected(temp.path());
    service
        .profile
        .as_mut()
        .unwrap()
        .queue
        .push_back(queued(12));
    service.save();
    assert!(!service.storage_failed());
    #[cfg(windows)]
    assert!(
        !String::from_utf8_lossy(&std::fs::read(&service.path).unwrap()).contains(&keys().secret)
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&service.path)
                .unwrap()
                .permissions()
                .mode()
                & 0o077,
            0
        );
    }
    let mut restored = LastFm::load(temp.path());
    let profile = restored.profile.as_ref().unwrap();
    assert!(profile.connected() && profile.now_playing && profile.history && !profile.local);
    assert_eq!(profile.queue[0].start, 12);
    assert!(!format!("{:?}", Message::LastFm(Action::Connect(keys()))).contains(&keys().secret));
    restored.disconnect();
    assert!(!restored.path.exists());
    assert!(LastFm::load(temp.path()).profile.is_none());
}

#[test]
fn read_recovery_never_overwrites_an_unreadable_queue() {
    let temp = tempfile::tempdir().unwrap();
    let mut original = connected(temp.path());
    original
        .profile
        .as_mut()
        .unwrap()
        .queue
        .push_back(queued(15));
    original.save();
    let good = std::fs::read(&original.path).unwrap();
    std::fs::write(&original.path, b"unreadable").unwrap();
    let mut service = LastFm::load(temp.path());
    assert!(service.storage_failed());
    service.account_changed();
    drop(service.update(Action::Retry));
    assert_eq!(std::fs::read(&service.path).unwrap(), b"unreadable");
    assert!(service.storage_failed() && service.profile.is_none());
    std::fs::write(&original.path, good).unwrap();
    drop(service.update(Action::Retry));
    assert!(!service.storage_failed());
    assert_eq!(service.profile.as_ref().unwrap().waiting(), 1);
    assert!(!service.profile.as_ref().unwrap().connected());
    assert!(!LastFm::load(temp.path()).profile.unwrap().connected());
}

#[test]
fn write_failure_still_allows_disconnect_and_retrying_removal() {
    let temp = tempfile::tempdir().unwrap();
    let mut service = connected(temp.path());
    std::fs::create_dir(&service.path).unwrap();
    service.save();
    assert!(service.storage_failed());
    drop(service.update(Action::Disconnect));
    assert!(service.profile.is_none());
    assert!(service.storage_failed());
    std::fs::remove_dir(&service.path).unwrap();
    drop(service.update(Action::Retry));
    assert!(!service.storage_failed());
    assert!(!service.path.exists());
}

/// One local HTTP response per call. No real browser, credentials or plays.
async fn exchange(
    service: &mut LastFm,
    run: impl FnOnce(&mut LastFm) -> Task<Message>,
    status: &str,
    body: &str,
) -> (String, Option<String>) {
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    service.endpoint = Some(format!("http://{}/2.0/", server.local_addr().unwrap()));
    service.next = Instant::now();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    run(service).spawn(tx);
    let (stream, _) = tokio::time::timeout(Duration::from_secs(3), server.accept())
        .await
        .unwrap()
        .unwrap();
    let mut connection = BufReader::new(stream);
    let mut headers = String::new();
    while !headers.ends_with("\r\n\r\n") {
        assert_ne!(connection.read_line(&mut headers).await.unwrap(), 0);
    }
    assert!(headers.starts_with("POST /2.0/ HTTP/1.1\r\n"));
    let headers = headers.to_lowercase();
    assert!(headers.contains("application/x-www-form-urlencoded"));
    let len = headers
        .lines()
        .find_map(|s| s.strip_prefix("content-length: "))
        .unwrap();
    let mut bytes = vec![0; len.parse().unwrap()];
    connection.read_exact(&mut bytes).await.unwrap();
    let form = String::from_utf8(bytes).unwrap();
    assert!(!form.contains(&keys().secret));
    let reply = format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
    connection.write_all(reply.as_bytes()).await.unwrap();
    let Some(Message::LastFm(Action::Answer(id, result))) = rx.recv().await else {
        panic!("no answer")
    };
    let mut opened = None;
    service.answer(id, result, |url| {
        opened = Some(url.to_string());
        true
    });
    (form, opened)
}

#[tokio::test]
async fn failed_browser_launch_can_be_retried_without_a_second_token() {
    let temp = tempfile::tempdir().unwrap();
    let mut service = LastFm::load(temp.path());
    drop(service.update(Action::Connect(keys())));
    let id = service.sequence;
    service.answer(id, Ok(Reply::Token("approval".into())), |_| false);
    assert!(service.can_finish());
    assert_eq!(service.error, Some(Error::Browser));
    assert_eq!(
        service.auth.as_ref().unwrap().token.as_deref(),
        Some("approval")
    );
    drop(service.update(Action::Cancel));
    assert!(!service.authorizing());
    assert!(!service.path.exists());
}

#[tokio::test]
async fn desktop_auth_requires_approval_and_never_posts_the_shared_secret() {
    let temp = tempfile::tempdir().unwrap();
    let mut service = LastFm::load(temp.path());
    let (form, url) = exchange(
        &mut service,
        |s| s.update(Action::Connect(keys())),
        "200 OK",
        r#"{"token":"challenge"}"#,
    )
    .await;
    assert!(form.contains("method=auth.getToken"));
    assert!(form.contains("api_sig=516d3f44dbfc22e69ab4d473a32e56ea"));
    assert_eq!(
        url.unwrap(),
        format!(
            "https://www.last.fm/api/auth/?api_key={}&token=challenge",
            keys().key
        )
    );
    assert!(service.can_finish() && service.profile.is_none());
    assert!(!service.path.exists());
    let finish = |s: &mut LastFm| s.update(Action::Finish);
    let (form, _) = exchange(&mut service, finish, "403 Forbidden", r#"{"error":14}"#).await;
    assert!(form.contains("api_sig=3bf1eac7ddceb5091bfe0a36ed4b35c0"));
    assert!(form.contains("token=challenge") && form.contains("method=auth.getSession"));
    assert!(service.can_finish() && service.error == Some(Error::Approval));
    assert!(!service.path.exists());
    exchange(
        &mut service,
        finish,
        "200 OK",
        r#"{"session":{"name":"Example","key":"ok"}}"#,
    )
    .await;
    assert!(service.profile.as_ref().unwrap().connected());
    assert!(service.path.exists());
    assert_eq!(service.profile.as_ref().unwrap().name, "Example");
}

#[tokio::test]
async fn now_playing_is_encoded_once_and_never_retried() {
    let temp = tempfile::tempdir().unwrap();
    let mut service = connected(temp.path());
    let song = track(Some(62_000));
    service.prepared();
    service.position(Some(&song), 100, None, false);
    service.position(Some(&song), 200, None, false);
    assert!(service.send_due(false).is_none());
    let (form, _) = exchange(
        &mut service,
        |s| s.send_due(true).unwrap(),
        "503 Busy",
        "{}",
    )
    .await;
    assert!(form.contains("method=track.updateNowPlaying"));
    assert!(form.contains("artist=%C3%81+%26+B"));
    assert!(form.contains("duration=62"));
    assert!(form.contains("trackNumber=3"));
    assert!(!form.contains("timestamp"));
    assert_eq!(service.error, Some(Error::Offline(0)));
    service.next = Instant::now();
    service.profile.as_mut().unwrap().retry_at = 0;
    assert!(service.send_due(true).is_none());
    assert_eq!(service.profile.as_ref().unwrap().waiting(), 0);
}

#[tokio::test]
async fn cached_batches_are_ordered_paced_and_never_retry_filtered_tracks() {
    let temp = tempfile::tempdir().unwrap();
    let mut service = connected(temp.path());
    service
        .profile
        .as_mut()
        .unwrap()
        .queue
        .extend((101..=151).map(queued));
    let batch = |s: &mut LastFm| s.send_due(false).unwrap();
    let (form, _) = exchange(&mut service, batch, "200 OK", r#"{"error":16}"#).await;
    assert!(form.contains("method=track.scrobble") && form.contains("chosenByUser%5B0%5D=0"));
    assert!(form.contains("timestamp%5B0%5D=101") && form.contains("timestamp%5B49%5D=150"));
    assert!(!form.contains("timestamp%5B50%5D"));
    let mut restored = LastFm::load(temp.path());
    assert!(
        restored.send_due(false).is_none(),
        "backoff survives restart"
    );
    let profile = restored.profile.as_mut().unwrap();
    assert_eq!(profile.waiting(), 51);
    profile.retry_at = 0;
    let (retry, _) = exchange(
        &mut restored,
        batch,
        "200 OK",
        r#"{"scrobbles":{"@attr":{"accepted":"49","ignored":1}}}"#,
    )
    .await;
    assert_eq!(form, retry);
    assert_eq!(restored.profile.as_ref().unwrap().waiting(), 1);
    assert_eq!(restored.error, Some(Error::Rejected));
    assert!(restored.send_due(false).is_none(), "next batch must wait");
    let (last, _) = exchange(
        &mut restored,
        batch,
        "200 OK",
        r#"{"scrobbles":{"@attr":{"accepted":1,"ignored":0}}}"#,
    )
    .await;
    assert!(last.contains("timestamp%5B0%5D=151"));
    assert_eq!(LastFm::load(temp.path()).profile.unwrap().waiting(), 0);
}

#[tokio::test]
async fn invalid_sessions_block_sending_and_the_queue_belongs_to_one_listener() {
    let temp = tempfile::tempdir().unwrap();
    let mut service = connected(temp.path());
    service.profile.as_mut().unwrap().queue.push_back(queued(1));
    for (name, waiting) in [("example", 1), ("SomeoneElse", 0)] {
        exchange(
            &mut service,
            |s| s.send_due(false).unwrap(),
            "403 Forbidden",
            r#"{"error":9}"#,
        )
        .await;
        assert!(!service.profile.as_ref().unwrap().connected());
        service.next = Instant::now();
        assert!(service.send_due(true).is_none());
        exchange(
            &mut service,
            |s| s.update(Action::Connect(keys())),
            "200 OK",
            r#"{"token":"challenge"}"#,
        )
        .await;
        let json = format!(r#"{{"session":{{"name":"{name}","key":"new"}}}}"#);
        exchange(&mut service, |s| s.update(Action::Finish), "200 OK", &json).await;
        assert_eq!(service.profile.as_ref().unwrap().waiting(), waiting);
    }
}

#[test]
fn cancel_and_disconnect_ignore_late_results() {
    let temp = tempfile::tempdir().unwrap();
    let mut service = LastFm::load(temp.path());
    drop(service.update(Action::Connect(keys())));
    let old = service.sequence;
    drop(service.update(Action::Cancel));
    drop(service.update(Action::Connect(keys())));
    service.answer(old, Ok(Reply::Token("expired".into())), |_| {
        panic!("late browser launch")
    });
    assert!(!service.can_finish());
    let old = service.sequence;
    service.disconnect();
    service.answer(
        old,
        Ok(Reply::Session {
            name: "old".into(),
            key: "late".into(),
        }),
        |_| false,
    );
    assert!(service.profile.is_none() && !service.path.exists());
}

#[test]
fn privacy_switches_cancel_work_and_drop_only_the_affected_queue() {
    let temp = tempfile::tempdir().unwrap();
    let mut service = connected(temp.path());
    drop(service.update(Action::Local));
    let profile = service.profile.as_mut().unwrap();
    let mut local = queued(2);
    local.song.local = true;
    profile.queue.extend([queued(1), local, queued(3)]);
    let _request = service.send_due(false).unwrap();
    let id = service.sequence;
    drop(service.update(Action::Local));
    assert!(
        service.flight.is_some(),
        "catalogue play is still in flight"
    );
    service.answer(id, Ok(Reply::Scrobbled { ignored: 0 }), |_| false);
    let filtered = LastFm::load(temp.path()).profile.unwrap();
    assert!(!filtered.local);
    assert_eq!(
        filtered.queue.iter().map(|p| p.start).collect::<Vec<_>>(),
        [3]
    );

    drop(service.update(Action::History));
    let profile = service.profile.as_ref().unwrap();
    assert!(!profile.history && profile.now_playing && profile.queue.is_empty());
    drop(service.update(Action::NowPlaying));
    let song = track(Some(50_000));
    service.prepared();
    service.position(Some(&song), 0, None, false);
    service.position(Some(&song), 100, None, false);
    assert!(service.play.start.is_none());
    assert!(service.send_due(true).is_none());
    assert!(LastFm::load(temp.path()).profile.unwrap().queue.is_empty());
}

#[tokio::test]
async fn rate_limited_plays_wait_and_pro_errors_require_reconnection() {
    let temp = tempfile::tempdir().unwrap();
    let mut service = connected(temp.path());
    service.profile.as_mut().unwrap().queue.push_back(queued(1));
    let batch = |s: &mut LastFm| s.send_due(false).unwrap();
    exchange(&mut service, batch, "429 Slow Down", r#"{"error":29}"#).await;
    let profile = service.profile.as_mut().unwrap();
    assert!(profile.retry_at >= Utc::now().timestamp() + 298);
    profile.retry_at = 0;
    profile.calls = MONTHLY_LIMIT;
    service.next = Instant::now();
    assert!(service.send_due(false).is_none());
    service.profile.as_mut().unwrap().month = 0;
    exchange(&mut service, batch, "403 Forbidden", r#"{"error":33}"#).await;
    assert_eq!(service.error, Some(Error::Pro));
    let profile = service.profile.as_ref().unwrap();
    assert_eq!(profile.calls, 1);
    assert!(!profile.connected() && profile.waiting() == 1);
}

#[tokio::test]
async fn engine_events_wait_for_the_new_deck_and_ignore_paused_time() {
    use am_audio::{Event, PathReport, Transport};
    let temp = tempfile::tempdir().unwrap();
    let (mut app, _) = App::new(crate::glass::preview_tests::services().await);
    app.lastfm = connected(temp.path());
    app.trust_library();
    let song = track(Some(62_000));
    app.now = Some(song.clone());
    app.queue = vec![song.clone(), song];
    app.transport = Transport::Playing;
    let position = |ms| {
        Message::Engine(Event::Position {
            position_ms: ms,
            duration_ms: Some(62_000),
        })
    };
    let prepared = Message::Engine(Event::Prepared {
        label: "new deck".into(),
        quality: am_core::SourceQuality::new(
            am_core::Codec::Pcm,
            am_core::SampleKind::S16,
            44_100,
            am_core::ChannelLayout::Stereo,
        ),
        path: PathReport::empty(),
    });
    drop(app.dispatch(position(15_000)));
    drop(app.dispatch(position(15_100)));
    assert!(app.lastfm.play.start.is_none());
    app.lastfm.expect_deck("new deck".into());
    let mut old = prepared.clone();
    if let Message::Engine(Event::Prepared { label, .. }) = &mut old {
        *label = "old deck".into();
    }
    drop(app.dispatch(old));
    drop(app.dispatch(position(16_000)));
    drop(app.dispatch(position(16_100)));
    assert!(app.lastfm.play.start.is_none(), "late old deck");
    drop(app.dispatch(prepared.clone()));
    drop(app.dispatch(position(0)));
    drop(app.dispatch(Message::Engine(Event::TransportChanged(Transport::Paused))));
    drop(app.dispatch(position(20_000)));
    drop(app.dispatch(position(20_100)));
    assert!(app.lastfm.play.start.is_none());
    drop(app.dispatch(Message::Engine(Event::TransportChanged(Transport::Playing))));
    drop(app.dispatch(position(30_000)));
    drop(app.dispatch(position(30_100)));
    let skip = app.lastfm.skip_action().expect("playing");
    drop(app.dispatch(Message::LastFm(skip)));
    assert!(app.lastfm.skip_action().is_none());
    drop(app.dispatch(prepared.clone()));
    drop(app.dispatch(position(30_200)));
    drop(app.dispatch(position(30_300)));
    assert!(
        app.lastfm.play.skipped,
        "output change must not reset the play"
    );
    app.expect_mix(60.0);
    drop(app.dispatch(Message::Engine(Event::NextStarted { id: String::new() })));
    let mut next = prepared;
    if let Message::Engine(Event::Prepared { label, .. }) = &mut next {
        label.clear();
    }
    drop(app.dispatch(next));
    drop(app.dispatch(position(4_000)));
    drop(app.dispatch(position(4_100)));
    assert_eq!(app.queue_index(), 1);
    assert!(
        app.lastfm.skip_action().is_some(),
        "a second play of the same song"
    );
    assert!(app.lastfm.profile.unwrap().queue.is_empty());
    app.services.engine.shutdown();
}

#[test]
fn track_links_keep_special_characters_in_their_own_url_segments() {
    let url = link(&["music", "AC/DC", "_", "C++ #1?"]);
    assert_eq!(url, "https://www.last.fm/music/AC%2FDC/_/C%2B%2B%20%231%3F");
}

#[tokio::test]
async fn a_missing_acknowledgement_preserves_the_batch() {
    let temp = tempfile::tempdir().unwrap();
    let mut service = connected(temp.path());
    service
        .profile
        .as_mut()
        .unwrap()
        .queue
        .push_back(queued(50));
    exchange(
        &mut service,
        |s| s.send_due(false).unwrap(),
        "200 OK",
        r#"{"scrobbles":{"@attr":{"accepted":0,"ignored":0}}}"#,
    )
    .await;
    assert_eq!(
        LastFm::load(temp.path()).profile.unwrap().queue[0].start,
        50
    );
    assert_eq!(service.error, Some(Error::Offline(0)));
}

#[test]
fn a_full_queue_keeps_the_batch_already_in_flight() {
    let temp = tempfile::tempdir().unwrap();
    let mut service = connected(temp.path());
    service
        .profile
        .as_mut()
        .unwrap()
        .queue
        .extend((0..CAPACITY as u64).map(queued));
    let _sending = service.send_due(false).unwrap();
    service.prepared();
    let song = track(Some(60_000));
    service
        .play
        .observe(0, Instant::now() - Duration::from_secs(31), 1000);
    service.position(Some(&song), 31_000, None, false);
    let queue = &service.profile.as_ref().unwrap().queue;
    assert_eq!(queue.len(), CAPACITY);
    assert_eq!(queue.front().unwrap().start, 0);
    assert_eq!(queue[api::BATCH].start, api::BATCH as u64 + 1);
}

#[test]
fn delayed_dispatch_credits_each_heard_report_exactly_once() {
    let start = Instant::now();
    let mut current = play(Some(60_000));
    current.observe(0, start, 100);
    for pos in (100..=3000).step_by(100) {
        current.observe(pos, start + Duration::from_secs(3), 103);
    }
    assert_eq!(current.listened, Duration::from_secs(3));
    current.observe(3000, start + Duration::from_secs(30), 130);
    assert_eq!(current.listened, Duration::from_secs(3));
}

#[test]
fn leaving_the_deck_cancels_its_unsent_now_playing_update() {
    let temp = tempfile::tempdir().unwrap();
    let mut service = connected(temp.path());
    service.play = play(Some(60_000));
    service.play.start = Some(1);
    let _sending = service.send_due(true).unwrap();
    let id = service.sequence;
    service.new_song();
    assert!(service.flight.is_none());
    service.answer(id, Err(Error::Session), |_| false);
    assert!(service.profile.unwrap().connected());
}

#[test]
fn toggling_local_sharing_does_not_erase_a_skip_or_receipt() {
    let temp = tempfile::tempdir().unwrap();
    let mut service = connected(temp.path());
    for submitted in [true, false] {
        service.new_song();
        drop(service.update(Action::Local));
        service.read_tags = true;
        service.play.submitted = submitted;
        service.play.accepted = submitted;
        service.play.skipped = !submitted;
        drop(service.update(Action::Local));
        assert_eq!(service.play.submitted, submitted);
        assert_eq!(service.play.accepted, submitted);
        assert_eq!(service.play.skipped, !submitted);
    }
}

#[tokio::test]
async fn a_proxy_error_is_not_a_permanent_scrobble_rejection() {
    let temp = tempfile::tempdir().unwrap();
    let mut service = connected(temp.path());
    service
        .profile
        .as_mut()
        .unwrap()
        .queue
        .push_back(queued(50));
    exchange(
        &mut service,
        |s| s.send_due(false).unwrap(),
        "403 Forbidden",
        "<html>blocked</html>",
    )
    .await;
    assert_eq!(service.profile.as_ref().unwrap().waiting(), 1);
}

#[test]
fn changing_playback_speed_uses_listening_time_and_never_seek_distance() {
    let start = Instant::now();
    let mut current = play(Some(60_000));
    current.speed = Some(0.5);
    current.observe(0, start, 20);
    current.observe(5000, start + Duration::from_secs(10), 30);
    assert_eq!(current.listened, Duration::from_secs(10));
    current.speed = Some(1.5);
    current.observe(20_000, start + Duration::from_secs(20), 40);
    assert_eq!(current.listened, Duration::from_secs(20));
    current.interrupt();
    current.observe(45_000, start + Duration::from_secs(25), 45);
    current.observe(59_850, start + Duration::from_millis(34_900), 55);
    assert!(current.scrobble(false).is_none());
    current.observe(60_000, start + Duration::from_secs(35), 55);
    assert_eq!(current.scrobble(false).unwrap().start, 20);
}

#[test]
fn private_mode_and_stale_metadata_never_start_a_play() {
    let temp = tempfile::tempdir().unwrap();
    let mut service = connected(temp.path());
    service.prepared();
    service.play = play(Some(60_000));
    service.play.start = Some(500);
    let stale = service.generation;
    drop(service.update(Action::Privacy));
    drop(service.update(Action::Tags(stale, Some(queued(500).song))));
    let song = track(Some(60_000));
    for position in [0, 100, 200] {
        service.position(Some(&song), position, None, false);
    }
    assert!(service.skip_action().is_none());
    assert!(service.send_due(true).is_none());
    assert!(service.play.song.is_none() && service.play.start.is_none());
    let mut restored = LastFm::load(temp.path());
    restored.prepared();
    restored.position(Some(&song), 500, None, false);
    restored.position(Some(&song), 600, None, false);
    assert!(restored.play.start.is_none());
}

#[test]
fn a_receipt_for_another_song_never_marks_the_current_one_scrobbled() {
    let temp = tempfile::tempdir().unwrap();
    let mut service = connected(temp.path());
    let mut old = queued(100);
    old.song.title = "Different song".into();
    service.profile.as_mut().unwrap().queue.push_back(old);
    let _sending = service.send_due(false).unwrap();
    let id = service.sequence;
    service.new_song();
    service.play = play(Some(60_000));
    service.play.start = Some(100);
    service.play.submitted = true;
    service.answer(id, Ok(Reply::Scrobbled { ignored: 0 }), |_| false);
    assert!(!service.play.accepted);
}

#[test]
fn local_opt_out_cancels_only_the_local_batch() {
    let temp = tempfile::tempdir().unwrap();
    let mut service = connected(temp.path());
    drop(service.update(Action::Local));
    let mut local = queued(1);
    local.song.local = true;
    service
        .profile
        .as_mut()
        .unwrap()
        .queue
        .extend([local, queued(2)]);
    let _sending = service.send_due(false).unwrap();
    let id = service.sequence;
    drop(service.update(Action::Local));
    assert!(service.flight.is_none());
    service.answer(id, Ok(Reply::Scrobbled { ignored: 0 }), |_| false);
    let pending = &service.profile.as_ref().unwrap().queue;
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].start, 2);
}
