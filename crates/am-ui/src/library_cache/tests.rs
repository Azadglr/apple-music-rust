use super::*;
use am_applemusic::{AppleClient, ClientConfig, Session, SessionStore};
use am_core::{Id, PlaylistFolder};
use std::path::Path;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

fn list(n: usize) -> Playlist {
    Playlist {
        id: Id::new("p.example"),
        name: "Night Drive".into(),
        description: None,
        artwork: None,
        track_count: Some(n as u32),
        curator: None,
        modified: Some("2026-06-14".into()),
        copyright: None,
        editable: true,
    }
}

fn songs(n: usize) -> Vec<Track> {
    (0..n)
        .map(|i| Track {
            id: Id::new(format!("i.{i}")),
            title: format!("Song {i}"),
            artist: "Preview".into(),
            album: "Album".into(),
            duration_ms: Some(188000),
            album_id: None,
            artist_id: None,
            disc_number: None,
            track_number: None,
            qualities: Vec::new(),
            artwork: None,
            has_lyrics: false,
            is_favourite: false,
            info: Default::default(),
        })
        .collect()
}

async fn fixture(dir: &Path, host: String) -> App {
    let mut services = crate::glass::preview_tests::services().await;
    let s = Arc::get_mut(&mut services).unwrap();
    s.paths.cache_dir = dir.join("cache");
    s.paths.data_dir = dir.to_path_buf();
    s.paths.config_file = dir.join("config.toml");
    s.session = SessionStore::new(dir.join("session.json"));
    let mut account = Session::new("synthetic", "example");
    account.web_only = true;
    s.session.save(&account).unwrap();
    let client = AppleClient::new(ClientConfig {
        host,
        max_retries: 1,
        timeout: Duration::from_secs(4),
        ..Default::default()
    })
    .unwrap();
    client.set_credentials(account.credentials());
    *s.apple.write() = Some(Arc::new(client));
    App::new(services).0
}

async fn mock_reply(server: &TcpListener, path: &str, body: serde_json::Value) {
    let (tcp, _) = tokio::time::timeout(Duration::from_secs(5), server.accept())
        .await
        .unwrap()
        .unwrap();
    let mut socket = BufReader::new(tcp);
    let mut request = String::new();
    while !request.ends_with("\r\n\r\n") {
        assert_ne!(socket.read_line(&mut request).await.unwrap(), 0);
    }
    assert!(request.starts_with(&format!("GET {path}")));
    let text = body.to_string();
    let reply=format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{text}", text.len());
    socket.write_all(reply.as_bytes()).await.unwrap();
}

#[tokio::test]
async fn a_warm_open_keeps_all_1852_rows_until_the_last_page() {
    use serde_json::json;
    let dir = tempfile::tempdir().unwrap();
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut app = fixture(
        dir.path(),
        format!("http://{}", server.local_addr().unwrap()),
    )
    .await;
    let store = app.library_cache.store.clone().unwrap();
    let p = list(1852);
    let mut rows = songs(1852);
    rows[999] = rows[2].clone();
    store.save(Record::Playlist(p.clone(), rows.clone()));
    store.idle().await;

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    app.open_playlist(p.id.0.clone(), false).spawn(tx);
    let msg = tokio::time::timeout(Duration::from_secs(3), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(msg, Message::LibraryCache(_)));
    drop(app.update(msg));
    assert_eq!(app.detail_tracks, rows);
    assert!(!app.detail_loading);
    assert!(app.now.is_none());
    let page = |a, b| {
        (a..b).map(|i|json!({"id":format!("i.{i}"),"attributes":{"name":format!("Updated {i}"),"artistName":"Preview","albumName":"Album"}})).collect::<Vec<_>>()
    };
    let first = json!({"data":[{"id":"p.example","attributes":{"name":"Night Drive","trackCount":1853},
        "relationships":{"tracks":{"data":page(0,100),"next":"/v1/me/library/playlists/p.example/tracks?cursor=second"}}}]});
    mock_reply(&server, "/v1/me/library/playlists/p.example", first).await;
    mock_reply(&server,"/v1/me/library/playlists/p.example/tracks",json!({"data":page(100,1300),"next":"/v1/me/library/playlists/p.example/tracks?cursor=last"})).await;
    assert!(
        rx.try_recv().is_err(),
        "a partial page reached the interface"
    );
    assert_eq!(app.detail_tracks.len(), 1852);
    mock_reply(
        &server,
        "/v1/me/library/playlists/p.example/tracks",
        json!({"data":page(1300,1853)}),
    )
    .await;
    drop(app.update(rx.recv().await.unwrap()));
    assert_eq!(app.detail_tracks.len(), 1853);
    assert_eq!(app.detail_tracks[1852].title, "Updated 1852");
    assert_eq!(app.detail_total, Some(1853));
    assert!(!app.detail_loading);
    store.idle().await;
    let (_, updated) = store.playlist(p.id.as_str()).await.unwrap();
    assert_eq!(updated, app.detail_tracks);
    app.services.engine.shutdown();
}

#[tokio::test]
async fn a_saved_sidebar_wins_the_race_with_offline_service_but_never_with_a_fresh_reply() {
    let dir = tempfile::tempdir().unwrap();
    let mut first = fixture(dir.path(), "http://127.0.0.1:0".into()).await;
    let p = list(2);
    let folder = PlaylistFolder {
        id: "folder".into(),
        name: "Favorites".into(),
        parent: None,
        playlists: vec![p.id.0.clone()],
    };
    let pins = vec![(p.id.0.clone(), None)];
    drop(first.update(Message::PlaylistsLoaded(
        0,
        Ok(vec![p.clone()]),
    )));
    first.playlist_folders = vec![folder.clone()];
    first.pinned_playlists = pins.clone();
    drop(first.remember_sidebar(true, false));
    first.library_cache.remember_songs(&songs(2), true);
    first.library_cache.remember_favourites(&songs(1), true);
    first
        .library_cache
        .remember_pins(&HashSet::from(["i.0".into()]), true);
    first.library_cache.store.as_ref().unwrap().idle().await;
    let (mut app, _) = App::new(first.services.clone());
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    app.library_cache.restore().spawn(tx);
    drop(app.update(rx.recv().await.unwrap()));
    assert_eq!(app.playlists, std::slice::from_ref(&p));
    assert_eq!(app.playlist_folders, [folder]);
    assert_eq!(app.pinned_playlists, pins);
    while let Some(msg) = rx.recv().await {
        drop(app.update(msg));
    }
    assert_eq!(app.library.tracks.len(), 2);
    assert!(app.account_songs_read);
    assert!(app.pinned_songs.contains("i.0"));
    assert!(app.favourite_ids.contains("i.0"));
    assert!(app.last_library_sync.is_none());
    drop(app.update(Message::PlaylistsLoaded(0, Ok(vec![]))));
    drop(app.update_library_cache(Update::Restore(
        0,
        Record::Sidebar {
            playlists: vec![p],
            folders: vec![],
            pins: vec![],
        },
    )));
    assert!(
        app.playlists.is_empty(),
        "a late read must not undo a live deletion"
    );
    app.library_cache.store.as_ref().unwrap().idle().await;
    app.services.engine.shutdown();
}

#[tokio::test]
async fn edits_failure_and_route_changes_survive_revalidation() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = fixture(dir.path(), "http://127.0.0.1:0".into()).await;
    let begin = |app: &mut App| {
        drop(app.open_playlist("p.example".into(), false));
        let generation = app.detail_generation;
        drop(app.update_library_cache(Update::Preview {
            generation,
            edits: app.playlist_edit_generation,
            rows: (list(3), songs(3)),
        }));
        assert_eq!(app.detail_tracks.len(), 3);
        generation
    };
    let generation = begin(&mut app);
    drop(app.update_library_cache(Update::Remote {
        generation,
        edits: 0,
        previewed: true,
        id: "p.example".into(),
        result: Err("offline".into()),
    }));
    assert_eq!(app.detail_tracks.len(), 3);
    assert!(!app.detail_loading && app.error.is_none());
    let generation = begin(&mut app);
    app.playlist_edit_generation += 1;
    app.detail_tracks.remove(1);
    let reply = || Update::Remote {
        generation,
        edits: 0,
        previewed: true,
        id: "p.example".into(),
        result: Ok((list(5), songs(5), None)),
    };
    drop(app.update_library_cache(reply()));
    assert_eq!(app.detail_tracks.len(), 2);
    let _ = begin(&mut app);
    drop(app.update_library_cache(reply()));
    assert_eq!(app.detail_tracks.len(), 3);
    assert!(app.library_cache.opening.is_some());
    drop(app.navigate(Screen::Settings));
    assert!(app.library_cache.opening.is_none());
    drop(app.update_library_cache(reply()));
    assert!(app.detail_tracks.is_empty());
    app.services.engine.shutdown();
}

#[tokio::test]
async fn no_library_crosses_accounts_or_returns_after_sign_out() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = fixture(dir.path(), "http://127.0.0.1:0".into()).await;
    let store = app.library_cache.store.clone().unwrap();
    let p = list(5);
    store.save(Record::Playlist(p.clone(), songs(5)));
    store.idle().await;
    assert!(store.playlist(p.id.as_str()).await.is_some());
    let other = Store::for_session(
        &app.services.paths.cache_dir,
        &Session::new("different-listener", "test"),
    )
    .unwrap();
    assert!(other.playlist(p.id.as_str()).await.is_none());
    drop(app.update(Message::DisconnectAccount));
    assert!(app.library_cache.store.is_none());
    store.save(Record::Playlist(p.clone(), songs(5)));
    store.idle().await;
    assert!(store.playlist(p.id.as_str()).await.is_none());
    drop(app.update_library_cache(Update::Restore(0, Record::Songs(songs(3)))));
    drop(app.update(Message::PlaylistsLoaded(0, Ok(vec![p]))));
    assert!(app.playlists.is_empty() && app.library.tracks.is_empty());
    app.services.engine.shutdown();
}

#[tokio::test]
async fn background_plan_is_incremental_and_never_downloads_a_station() {
    let dir = tempfile::tempdir().unwrap();
    let app = fixture(dir.path(), "http://127.0.0.1:0".into()).await;
    let store = app.library_cache.store.clone().unwrap();
    let p = list(3);
    let mut station = list(3);
    station.id = Id::new("p.station");
    station.name = "Station of Sample".into();
    let mut local = list(3);
    local.id = Id::new("db:123");
    assert_eq!(
        store.plan(vec![p.clone(), station, local, p.clone()]),
        std::slice::from_ref(&p)
    );
    store.save(Record::Playlist(p.clone(), songs(3)));
    store.idle().await;
    assert!(store.plan(vec![p.clone()]).is_empty());
    assert_eq!(store.plan(vec![list(4)]), [list(4)]);
    let mut edited = p.clone();
    edited.modified = Some("2026-07-01".into());
    assert_eq!(store.plan(vec![edited.clone()]), [edited]);
    store.save(Record::Playlist(p.clone(), songs(2)));
    store.idle().await;
    assert_eq!(store.playlist(p.id.as_str()).await.unwrap().1.len(), 3);
    assert!(store.plan(vec![]).is_empty());
    assert!(store.playlist(p.id.as_str()).await.is_none());
    app.services.engine.shutdown();
}

#[tokio::test]
async fn disabled_cache_forgets_disk_details_and_ignores_stale_background_results() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = fixture(dir.path(), "http://127.0.0.1:0".into()).await;
    let store = app.library_cache.store.as_ref().unwrap().clone();
    let tunes = songs(2);
    let p = list(2);
    app.playlists = vec![p.clone()];
    app.library.account_tracks = tunes.clone();
    app.library_cache.remember_songs(&tunes, true);
    store.idle().await;
    let downloads = app.services.paths.data_dir.join("downloads");
    std::fs::create_dir_all(&downloads).unwrap();
    std::fs::write(downloads.join("keep"), "existing").unwrap();
    let plan = app.library_cache.plan;
    drop(app.update(Message::SetLibraryCache(false)));
    assert!(app.library_cache.store.is_none());
    assert!(app.config().library.disable_snapshots);
    assert_eq!(app.library.account_tracks, tunes);
    assert!(store.read("songs").await.is_none());
    assert!(downloads.join("keep").exists());
    drop(app.update(Message::SetLibraryCache(true)));
    let current = app.library_cache.store.as_ref().unwrap().clone();
    let old = warm::Work::Finished {
        id: p.id.0.clone(),
        retry: false,
        edits: 0,
        rows: Some(Ok(Box::new((p.clone(), tunes)))),
    };
    drop(app.update_library_cache(Update::Warm(plan, old)));
    current.idle().await;
    assert!(current.playlist(p.id.as_str()).await.is_none());
    app.services.engine.shutdown();
}

#[tokio::test]
async fn saved_cover_has_no_signature_and_uses_the_existing_size_specific_artwork() {
    let dir = tempfile::tempdir().unwrap();
    let disk = Store::for_session(dir.path(), &Session::new("one", "example")).unwrap();
    let mut rows = songs(1);
    let art = am_core::Artwork {
        url_template: concat!(
            "https://fixture.blobstore.apple.com/photo/{w}x{h}.jpg",
            "?X-Amz-Signature=temporary&color=red"
        )
        .into(),
        width: Some(2048),
        height: Some(2048),
    };
    rows[0].artwork = Some(art.clone());
    disk.save(Record::Songs(rows));
    disk.idle().await;
    let Some(Record::Songs(songs)) = disk.read("songs").await else {
        panic!("missing songs")
    };
    let saved = songs[0].artwork.as_ref().unwrap();
    assert!(saved.url_template.starts_with(DISK_ART));
    assert!(!saved.url_template.contains("temporary"));
    for size in [160, 800] {
        let live = crate::artwork_cache_key(&art.sized(size));
        let from_disk = crate::artwork_cache_key(&saved.sized(size));
        assert_eq!(from_disk, live);
        let (missing, bytes) = crate::download_artwork(
            reqwest::Client::new(),
            dir.path().into(),
            saved.sized(size),
            from_disk.clone(),
        )
        .await;
        assert!(bytes.is_empty() && missing.starts_with(DISK_ART));
        crate::artwork_disk::write(dir.path(), &live, b"existing artwork").await;
        let (id, bytes) = crate::download_artwork(
            reqwest::Client::new(),
            dir.path().into(),
            saved.sized(size),
            from_disk.clone(),
        )
        .await;
        assert_eq!(id, live);
        assert_eq!(bytes, b"existing artwork");
    }
}

#[tokio::test]
async fn sidebar_can_fill_an_unopened_playlist_one_page_at_a_time() {
    use serde_json::json;
    let dir = tempfile::tempdir().unwrap();
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut app = fixture(
        dir.path(),
        format!("http://{}", server.local_addr().unwrap()),
    )
    .await;
    let p = list(4);
    app.playlists = vec![p.clone()];
    app.playlist_edit_generation = 7;
    let plan = app.library_cache.plan;
    let work = warm::Work::Planned(vec![p.id.0.clone()]);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    app.update_library_cache(Update::Warm(plan, work)).spawn(tx);
    let first = json!({"data":[{"id":"p.example","attributes":{"name":"Night Drive","trackCount":4},
        "relationships":{"tracks":{"data":[{"id":"i.1"}],"next":"/v1/playlists/tracks?cursor=second"}}}]});
    mock_reply(&server, "/v1/me/library/playlists/p.example", first).await;
    mock_reply(
        &server,
        "/v1/playlists/tracks",
        json!({"data":[{"id":"i.2"},{"id":"i.3"}]}),
    )
    .await;
    drop(app.update(rx.recv().await.unwrap()));
    let store = app.library_cache.store.as_ref().unwrap();
    store.idle().await;
    let (saved, rows) = store.playlist(p.id.as_str()).await.unwrap();
    // The last page is authoritative even if the reported total included
    // a song that is no longer available.
    assert_eq!(saved.track_count, Some(3));
    assert_eq!(rows.len(), 3);
    assert!(app.detail_tracks.is_empty());
    assert!(app.now.is_none());
    app.services.engine.shutdown();
}

#[tokio::test]
async fn the_foreground_cancels_a_scheduled_download_for_the_same_list() {
    let dir = tempfile::tempdir().unwrap();
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut app = fixture(
        dir.path(),
        format!("http://{}", server.local_addr().unwrap()),
    )
    .await;
    let p = list(1);
    let plan = app.library_cache.plan;
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    app.update_library_cache(Update::Warm(
        plan,
        warm::Work::Planned(vec![p.id.0.clone()]),
    ))
    .spawn(tx);
    let _open = app.open_playlist(p.id.0.clone(), false);
    let update = tokio::time::timeout(Duration::from_secs(1), rx.recv())
        .await
        .unwrap()
        .unwrap();
    drop(app.update(update));
    assert!(
        tokio::time::timeout(Duration::from_millis(30), server.accept())
            .await
            .is_err()
    );
    app.services.engine.shutdown();
}

#[tokio::test]
async fn restore_home_before_refresh_without_saving_stream_addresses_or_external_links() {
    use am_applemusic::home::{HomeItem, HomeSection, ItemKind};
    let dir = tempfile::tempdir().unwrap();
    let mut app = fixture(dir.path(), "http://127.0.0.1:0".into()).await;
    let card = HomeItem {
        kind: ItemKind::Album,
        id: "123".into(),
        title: "Example".into(),
        subtitle: "Demo".into(),
        artwork: None,
        motion: Some("private-demo-address".into()),
    };
    let link = HomeItem {
        kind: ItemKind::Link,
        id: "https://example.invalid/".into(),
        ..card.clone()
    };
    let shelf = HomeSection {
        title: "Top Picks".into(),
        hero: true,
        items: vec![card, link],
        ..Default::default()
    };
    app.home.loading = true;
    app.home_loaded(Ok(vec![shelf]));
    let store = app.library_cache.store.clone().unwrap();
    store.idle().await;
    let saved = store.read("home").await.unwrap();
    let (mut next, _) = App::new(app.services.clone());
    drop(next.update_library_cache(Update::Restore(0, saved.clone())));
    assert_eq!(next.home.sections[0].items.len(), 1);
    assert!(next.home.sections[0].items[0].motion.is_none());
    drop(next.load_home());
    assert!(
        next.home.loading,
        "saved shelves do not suppress a fresh request"
    );
    next.home_loaded(Ok(vec![]));
    drop(next.update_library_cache(Update::Restore(0, saved)));
    assert!(next.home.sections.is_empty());
    store.idle().await;
    app.services.engine.shutdown();
}

#[tokio::test]
async fn late_pin_and_home_results_cannot_follow_a_login_change() {
    use crate::track_menu::TrackMenuMessage;
    let dir = tempfile::tempdir().unwrap();
    let mut app = fixture(dir.path(), "http://127.0.0.1:0".into()).await;
    let previous = app.library_cache.login;
    app.forget_account_library();
    app.pinned_songs.insert("i.new".into());
    drop(app.update_track_menu(TrackMenuMessage::Pinned {
        account: previous,
        id: "i.new".into(),
        pin: true,
        result: Err("old".into()),
    }));
    drop(app.update_track_menu(TrackMenuMessage::PinsLoaded(previous, vec![])));
    assert!(app.pinned_songs.contains("i.new"));
    app.home.loading = true;
    drop(app.update(Message::HomeLoaded(previous, Ok(vec![Default::default()]))));
    assert!(app.home.loading && app.home.sections.is_empty());
    app.services.engine.shutdown();
}
