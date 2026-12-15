//! Iced user interface.
//!
//! ## Boundaries
//!
//! The UI owns no playback state of its own: transport, position and path verdict all
//! arrive from `am-audio` events and are rendered as they come. That is deliberate —
//! the interface can never show "playing" while the engine is stopped, or a bit-perfect
//! badge the engine did not confirm.
//!
//! ## Layout
//!
//! Sidebar, content, player bar. The player bar is a fixed region with its own
//! background layer, which is what keeps it legible over scrolling artwork.

mod theme;
mod views;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use am_audio::{Engine, Event, PathReport, Transport};
use am_automix::Profile;
use am_catalog::{Catalog, SearchResults};
use am_config::{Config, Paths};
use am_core::{Album, Artwork, Id, Playlist, QualityTier, Track};
use am_output::DeviceInfo;
use am_platform::PlatformInfo;
use iced::widget::{column, container, image, row, scrollable, text, Space};
use iced::{Element, Length, Subscription, Task};
use parking_lot::Mutex;

pub use theme::Palette;

/// Shared slot used to carry a decoded source through a `Clone`-able message.
#[derive(Clone, Default)]
pub struct SourceSlot(Arc<Mutex<Option<Box<dyn am_audio::TrackSource>>>>);

impl std::fmt::Debug for SourceSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SourceSlot")
    }
}

impl SourceSlot {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn put(&self, source: Box<dyn am_audio::TrackSource>) {
        *self.0.lock() = Some(source);
    }

    pub fn take(&self) -> Option<Box<dyn am_audio::TrackSource>> {
        self.0.lock().take()
    }
}

/// Live numbers shown by the debug panel.
#[derive(Debug, Clone)]
pub struct LiveStats {
    pub source: am_core::SourceQuality,
    pub sink: Option<am_output::DeviceFormat>,
    pub bit_perfect: bool,
    pub ring_bytes: u64,
    pub consumed_frames: u64,
    pub underruns: u64,
    pub frames_written: u64,
    pub volume: f32,
}

pub struct Services {
    pub catalog: Catalog,
    pub engine: Arc<Engine>,
    pub events: Mutex<std::sync::mpsc::Receiver<Event>>,
    pub config: Mutex<Config>,
    pub paths: Paths,
    pub platform: PlatformInfo,
    pub key_source: Arc<dyn am_applemusic::KeySource>,
    /// Shared live switch for slow-connection RAM caching, read by every stream.
    pub ram_cache: Arc<am_applemusic::RamCachePolicy>,
    /// Shared with the catalog, so connecting an account is visible everywhere.
    pub apple: Arc<parking_lot::RwLock<Option<Arc<am_applemusic::AppleClient>>>>,
    pub session: am_applemusic::SessionStore,
    pub storefront: Mutex<am_core::Storefront>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Screen {
    Home,
    Browse,
    Search,
    Library,
    Album(String),
    Artist(String),
    Playlist(String),
    Queue,
    Lyrics,
    Settings,
    Devices,
    Diagnostics,
    Account,
    FullPlayer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Repeat {
    Off,
    All,
    One,
}

#[derive(Debug, Clone)]
pub enum Message {
    Navigate(Screen),
    Back,
    SearchChanged(String),
    SearchSubmitted,
    SearchDone(Result<SearchResults, String>),
    QualitiesLoaded(Vec<(String, QualityTier)>),
    LoadPlaylists,
    PlaylistsLoaded(Result<Vec<am_core::Playlist>, String>),
    RefreshLibrary,
    LibraryLoaded(Box<LibrarySnapshot>),
    OpenAlbum(String),
    AlbumLoaded(Result<(Album, Vec<Track>), String>),
    OpenPlaylist(String),
    PlaylistLoaded(Result<(Playlist, Vec<Track>), String>),
    PlayTrack(Box<Track>),
    TrackReady {
        track: Box<Track>,
        source: SourceSlot,
    },
    LocalPathReady {
        track: Box<Track>,
        path: PathBuf,
    },
    TrackFailed {
        track: Box<Track>,
        error: String,
    },
    TogglePlay,
    Pause,
    Next,
    Previous,
    Seek(f32),
    SeekReleased,
    SetVolume(f32),
    ToggleDebug,
    ToggleSlowNetwork,
    ToggleShuffle,
    CycleRepeat,
    ToggleAutomix,
    SetProfile(Profile),
    ToggleExclusive,
    ToggleTheme,
    LoadDevices,
    DevicesLoaded(Result<Vec<DeviceInfo>, String>),
    SelectDevice(String),
    LoadLyrics(String),
    LyricsLoaded(Result<String, String>),
    Tick,
    Engine(Event),
    ScrubberMoved(f32),
    ToggleDiagnostics,
    SaveConfig,
    ConfigSaved(Result<(), String>),
    ScanLibrary,
    Scanned(Result<String, String>),
    ImportFolder,
    FolderPicked(Option<PathBuf>),
    FolderChanged(String),
    ArtworkLoaded {
        url: String,
        bytes: Vec<u8>,
    },
    OpenAccount,
    LoginEmailChanged(String),
    LoginPasswordChanged(String),
    LoginCodeChanged(String),
    LoginSubmit,
    LoginStarted(Result<am_auth::Outcome, String>),
    LoginCodeSubmit,
    ConnectAccount,
    AccountConnected(Box<ConnectedAccount>),
    DisconnectAccount,
    KeysPressed(Vec<String>),
    DismissStatus,
}

/// Payload of a successful sign-in.
#[derive(Debug, Clone)]
pub struct ConnectedAccount {
    pub client: Option<Arc<am_applemusic::AppleClient>>,
    pub storefront: String,
    pub failure: Option<String>,
}

impl ConnectedAccount {
    fn failed(reason: String) -> Self {
        Self {
            client: None,
            storefront: String::new(),
            failure: Some(reason),
        }
    }
}

#[derive(Debug, Default, Clone)]
pub struct LibrarySnapshot {
    pub tracks: Vec<Track>,
    pub albums: Vec<Album>,
    pub artists: Vec<am_core::Artist>,
    pub playlists: Vec<Playlist>,
    pub local_folders: Vec<String>,
}

pub struct App {
    services: Arc<Services>,
    screen: Screen,
    history: Vec<Screen>,
    search: String,
    results: Option<SearchResults>,
    playlists: Vec<am_core::Playlist>,
    library: LibrarySnapshot,
    detail_tracks: Vec<Track>,
    detail_title: String,
    queue: Vec<Track>,
    queue_index: usize,
    now: Option<Track>,
    transport: Transport,
    position_ms: u64,
    duration_ms: Option<u64>,
    scrubbing: Option<f32>,
    volume: f32,
    debug: bool,
    stats: Option<LiveStats>,
    shuffle: bool,
    repeat: Repeat,
    automix: bool,
    profile: Profile,
    exclusive: bool,
    dark: bool,
    path: PathReport,
    devices: Vec<DeviceInfo>,
    lyrics: Vec<String>,
    artwork: HashMap<String, image::Handle>,
    status: Option<String>,
    error: Option<String>,
    progress: Option<(u64, Option<u64>)>,
    cookie_input: String,
    login_email: String,
    login_password: String,
    login_code: String,
    pending_2fa: Option<am_auth::PendingTwoFactor>,
    /// Store session returned by the password sign-in, persisted with the catalog session.
    pending_store: Option<am_auth::store::StoreSession>,
    account_busy: bool,
    account_note: Option<String>,
    folder_input: String,
    /// Measured tier per track id, filled in the background after a search.
    quality_hint: HashMap<String, QualityTier>,
}

impl App {
    pub fn new(services: Arc<Services>) -> (Self, Task<Message>) {
        let config = services.config.lock().clone();
        let app = Self {
            services,
            screen: Screen::Home,
            history: Vec::new(),
            search: String::new(),
            results: None,
            playlists: Vec::new(),
            library: LibrarySnapshot::default(),
            detail_tracks: Vec::new(),
            detail_title: String::new(),
            queue: Vec::new(),
            queue_index: 0,
            now: None,
            transport: Transport::Idle,
            position_ms: 0,
            duration_ms: None,
            scrubbing: None,
            volume: config.audio.volume,
            debug: config.ui.debug,
            stats: None,
            shuffle: false,
            repeat: Repeat::Off,
            automix: config.automix.enabled,
            profile: profile_from(&config.automix.profile),
            exclusive: config.audio.output_mode == am_config::OutputMode::Exclusive,
            dark: config.ui.dark,
            path: PathReport::empty(),
            devices: Vec::new(),
            lyrics: Vec::new(),
            artwork: HashMap::new(),
            status: None,
            error: None,
            progress: None,
            cookie_input: String::new(),
            login_email: String::new(),
            login_password: String::new(),
            login_code: String::new(),
            pending_2fa: None,
            pending_store: None,
            account_busy: false,
            account_note: None,
            folder_input: String::new(),
            quality_hint: HashMap::new(),
        };
        (
            app,
            Task::batch([
                Task::done(Message::RefreshLibrary),
                Task::done(Message::LoadDevices),
            ]),
        )
    }

    fn navigate(&mut self, screen: Screen) -> Task<Message> {
        if self.screen == screen {
            return Task::none();
        }
        self.history.push(self.screen.clone());
        self.screen = screen.clone();
        match screen {
            Screen::Library => Task::done(Message::RefreshLibrary),
            Screen::Devices => Task::done(Message::LoadDevices),
            _ => Task::none(),
        }
    }

    fn back(&mut self) {
        if let Some(previous) = self.history.pop() {
            self.screen = previous;
        }
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Navigate(screen) => {
                if matches!(screen, Screen::Home) {
                    let task = self.navigate(screen);
                    return Task::batch([task, Task::done(Message::LoadPlaylists)]);
                }
                return self.navigate(screen);
            }
            Message::Back => self.back(),
            Message::DismissStatus => {
                self.status = None;
                self.error = None;
            }
            Message::LoadPlaylists => {
                let catalog = self.services.catalog.clone_refs();
                return Task::perform(
                    async move {
                        catalog
                            .library_playlists(50)
                            .await
                            .map_err(|e| e.to_string())
                    },
                    Message::PlaylistsLoaded,
                );
            }
            Message::PlaylistsLoaded(result) => match result {
                Ok(playlists) => self.playlists = playlists,
                Err(error) => self.error = Some(error),
            },
            Message::SearchChanged(value) => self.search = value,
            Message::SearchSubmitted => {
                let term = self.search.trim().to_string();
                if term.is_empty() {
                    return Task::none();
                }
                let catalog = self.services.catalog.clone_refs();
                return Task::perform(
                    async move { catalog.search(&term, 50).await.map_err(|e| e.to_string()) },
                    Message::SearchDone,
                );
            }
            Message::SearchDone(result) => match result {
                Ok(results) => {
                    let ids: Vec<String> = results
                        .tracks
                        .iter()
                        .take(40)
                        .map(|t| t.id.0.clone())
                        .collect();
                    self.results = Some(results);
                    return self.probe_qualities(ids);
                }
                Err(e) => self.error = Some(e),
            },
            Message::QualitiesLoaded(rows) => {
                for (id, tier) in rows {
                    if tier != QualityTier::Unknown {
                        self.quality_hint.insert(id, tier);
                    }
                }
            }
            Message::RefreshLibrary => {
                let catalog = self.services.catalog.clone_refs();
                let db = self.services.catalog.db().clone();
                return Task::perform(load_library(catalog, db), |r| {
                    Message::LibraryLoaded(Box::new(r))
                });
            }
            Message::LibraryLoaded(snapshot) => self.library = *snapshot,
            Message::OpenAlbum(id) => {
                let catalog = self.services.catalog.clone_refs();
                return Task::batch([
                    self.navigate(Screen::Album(id.clone())),
                    Task::perform(
                        async move {
                            if am_catalog::is_local(&id) {
                                let title = id.strip_prefix("local:").unwrap_or(&id).to_string();
                                let tracks = catalog
                                    .local_album_tracks(&title)
                                    .await
                                    .map_err(|e| e.to_string())?;
                                let album = Album {
                                    id: Id::new(id.clone()),
                                    title: title.clone(),
                                    artist: tracks
                                        .first()
                                        .map(|t| t.artist.clone())
                                        .unwrap_or_default(),
                                    artwork: None,
                                    track_count: Some(tracks.len() as u32),
                                    release_date: None,
                                    best_quality: None,
                                };
                                Ok((album, tracks))
                            } else {
                                catalog.apple_album(&id).await.map_err(|e| e.to_string())
                            }
                        },
                        Message::AlbumLoaded,
                    ),
                ]);
            }
            Message::AlbumLoaded(result) => match result {
                Ok((album, tracks)) => {
                    self.detail_title = album.title.clone();
                    self.detail_tracks = tracks;
                    return self.load_artwork(album.artwork.clone().as_ref());
                }
                Err(e) => self.error = Some(e),
            },
            Message::OpenPlaylist(id) => {
                let catalog = self.services.catalog.clone_refs();
                return Task::batch([
                    self.navigate(Screen::Playlist(id.clone())),
                    Task::perform(
                        async move { catalog.apple_playlist(&id).await.map_err(|e| e.to_string()) },
                        Message::PlaylistLoaded,
                    ),
                ]);
            }
            Message::PlaylistLoaded(result) => match result {
                Ok((playlist, tracks)) => {
                    self.detail_title = playlist.name.clone();
                    self.detail_tracks = tracks;
                    return self.load_artwork(playlist.artwork.clone().as_ref());
                }
                Err(e) => self.error = Some(e),
            },
            Message::PlayTrack(track) => return self.play(*track),
            Message::TrackReady { track, source } => {
                if let Some(decoded) = source.take() {
                    self.services.engine.load(decoded, true);
                    self.status = Some(format!("Riproduzione: {}", track.title));
                    self.now = Some(*track);
                    self.position_ms = 0;
                }
            }
            Message::LocalPathReady { track, path } => {
                self.services.engine.load_file(path, true);
                self.status = Some(format!("Riproduzione: {}", track.title));
                self.now = Some(*track);
                self.position_ms = 0;
            }
            Message::TrackFailed { track, error } => {
                self.error = Some(format!("{}: {error}", track.title));
            }
            Message::TogglePlay => match self.transport {
                Transport::Playing => {
                    self.services.engine.pause();
                }
                _ => self.services.engine.play(),
            },
            Message::Pause => self.services.engine.pause(),
            Message::Next => {
                self.queue_index = (self.queue_index + 1).min(self.queue.len().saturating_sub(1));
                if let Some(next) = self.queue.get(self.queue_index).cloned() {
                    return self.play(next);
                }
            }
            Message::Previous => {
                self.queue_index = self.queue_index.saturating_sub(1);
                if let Some(previous) = self.queue.get(self.queue_index).cloned() {
                    return self.play(previous);
                }
            }
            Message::Seek(ms) => {
                self.scrubbing = None;
                self.position_ms = f32_to_ms(ms);
                self.services
                    .engine
                    .seek(Duration::from_millis(f32_to_ms(ms)));
            }
            Message::SeekReleased => {
                if let Some(ms) = self.scrubbing.take() {
                    let target = Duration::from_millis(f32_to_ms(ms));
                    // Show the new point immediately; the engine confirms it right after.
                    self.position_ms = f32_to_ms(ms);
                    self.services.engine.seek(target);
                }
            }
            Message::ScrubberMoved(ms) => self.scrubbing = Some(ms),
            Message::SetVolume(value) => {
                self.volume = value;
                self.services.engine.set_volume(value);
                self.services.config.lock().audio.volume = value;
            }
            Message::ToggleDebug => {
                self.debug = !self.debug;
                let on = self.debug;
                self.services.config.lock().ui.debug = on;
                self.services.engine.set_debug(on);
                if !on {
                    self.stats = None;
                }
            }
            Message::ToggleSlowNetwork => {
                let enabled = {
                    let mut config = self.services.config.lock();
                    config.apple_music.cache_track_in_ram = !config.apple_music.cache_track_in_ram;
                    config.apple_music.cache_track_in_ram
                };
                self.services.ram_cache.set_enabled(enabled);
                self.status = Some(if enabled {
                    "Modalità connessione lenta attivata".into()
                } else {
                    "Modalità connessione lenta disattivata".into()
                });
            }
            Message::ToggleShuffle => self.shuffle = !self.shuffle,
            Message::CycleRepeat => {
                self.repeat = match self.repeat {
                    Repeat::Off => Repeat::All,
                    Repeat::All => Repeat::One,
                    Repeat::One => Repeat::Off,
                }
            }
            Message::ToggleAutomix => {
                self.automix = !self.automix;
                self.services.config.lock().automix.enabled = self.automix;
            }
            Message::SetProfile(profile) => {
                self.profile = profile;
                self.services.config.lock().automix.profile = format!("{profile:?}").to_lowercase();
            }
            Message::ToggleExclusive => {
                self.exclusive = !self.exclusive;
                let mode = if self.exclusive {
                    am_config::OutputMode::Exclusive
                } else {
                    am_config::OutputMode::Shared
                };
                let device = {
                    let mut config = self.services.config.lock();
                    config.audio.output_mode = mode;
                    config.audio.device.clone()
                };
                // Apply on the running engine: no restart needed.
                let open_mode = if self.exclusive {
                    am_output::OpenMode::Exclusive
                } else {
                    am_output::OpenMode::Shared
                };
                self.services.engine.reconfigure(open_mode, device);
                self.devices.clear();
                return Task::done(Message::LoadDevices);
            }
            Message::ToggleTheme => {
                self.dark = !self.dark;
                self.services.config.lock().ui.dark = self.dark;
            }
            Message::LoadDevices => {
                let mode = if self.exclusive {
                    am_output::OpenMode::Exclusive
                } else {
                    am_output::OpenMode::Shared
                };
                return Task::perform(
                    async move { am_output::enumerate_for(mode).map_err(|e| e.to_string()) },
                    Message::DevicesLoaded,
                );
            }
            Message::DevicesLoaded(result) => match result {
                Ok(devices) => self.devices = devices,
                Err(e) => self.error = Some(e),
            },
            Message::SelectDevice(key) => {
                let device = {
                    let mut config = self.services.config.lock();
                    config.audio.device = Some(key.clone());
                    config.audio.device.clone()
                };
                let open_mode = if self.exclusive {
                    am_output::OpenMode::Exclusive
                } else {
                    am_output::OpenMode::Shared
                };
                self.services.engine.reconfigure(open_mode, device);
                self.status = Some("Dispositivo selezionato".into());
            }
            Message::LoadLyrics(id) => {
                let catalog = self.services.catalog.clone_refs();
                return Task::perform(
                    async move { catalog.lyrics(&id).await.map_err(|e| e.to_string()) },
                    Message::LyricsLoaded,
                );
            }
            Message::LyricsLoaded(result) => match result {
                Ok(lrc) => {
                    self.lyrics = lrc.lines().map(str::to_string).collect();
                    if self.lyrics.is_empty() {
                        self.status = Some("Nessun testo disponibile".into());
                    }
                }
                Err(e) => self.error = Some(e),
            },
            Message::Tick => {
                let events: Vec<Event> = {
                    let receiver = self.services.events.lock();
                    let mut drained = Vec::new();
                    while let Ok(event) = receiver.try_recv() {
                        drained.push(event);
                        if drained.len() > 64 {
                            break;
                        }
                    }
                    drained
                };
                for event in events {
                    self.apply_engine_event(event);
                }
            }
            Message::Engine(event) => self.apply_engine_event(event),
            Message::ToggleDiagnostics => {
                self.services.config.lock().ui.show_diagnostics = true;
                return self.navigate(Screen::Diagnostics);
            }
            Message::SaveConfig => {
                let config = self.services.config.lock().clone();
                let path = self.services.paths.config_file.clone();
                return Task::perform(
                    async move { config.save(&path).map_err(|e| e.to_string()) },
                    Message::ConfigSaved,
                );
            }
            Message::ConfigSaved(result) => match result {
                Ok(()) => self.status = Some("Impostazioni salvate".into()),
                Err(e) => self.error = Some(e),
            },
            Message::ScanLibrary => {
                return Task::perform(
                    async move { Ok("Scansione avviata".to_string()) },
                    Message::Scanned,
                )
            }
            Message::Scanned(result) => match result {
                Ok(text) => {
                    self.status = Some(text);
                    return Task::done(Message::RefreshLibrary);
                }
                Err(e) => self.error = Some(e),
            },
            Message::FolderChanged(value) => self.folder_input = value,
            Message::ImportFolder => {
                let path = self.folder_input.trim().to_string();
                if path.is_empty() {
                    self.status =
                        Some("incolla il percorso di una cartella nelle impostazioni".into());
                    return Task::none();
                }
                return Task::done(Message::FolderPicked(Some(PathBuf::from(path))));
            }
            Message::FolderPicked(Some(path)) => {
                let db = self.services.catalog.db().clone();
                let library = self.services.config.lock().library.clone();
                let config = am_local::ScanConfig {
                    extensions: library.extensions.clone(),
                    min_file_bytes: library.min_file_bytes,
                    max_depth: 24,
                    max_files: 200_000,
                };
                return Task::perform(
                    async move {
                        let report = am_local::scan_folder(&db, &path, &config)
                            .await
                            .map_err(|e| e.to_string())?;
                        Ok(format!(
                            "Importati {} file ({} saltati)",
                            report.imported, report.skipped
                        ))
                    },
                    Message::Scanned,
                );
            }
            Message::FolderPicked(None) => {}
            Message::ArtworkLoaded { url, bytes } => {
                self.artwork.insert(url, image::Handle::from_bytes(bytes));
            }
            Message::OpenAccount => {
                return self.navigate(Screen::Account);
            }
            Message::ConnectAccount => {
                let cookie = self.cookie_input.trim().to_string();
                if cookie.is_empty() {
                    self.error = Some("incolla il valore del cookie media-user-token".into());
                    return Task::none();
                }
                let pending_store = self.pending_store.clone();
                let config = self.config();
                let storefront = self.services.storefront.lock().clone();
                let store = self.services.session.clone();
                let previous_store = store.load().and_then(|session| session.store);
                let language = config.apple_music.language.clone();
                self.account_busy = true;
                self.account_note = Some("accesso in corso…".into());
                return Task::perform(
                    async move {
                        let client_config = am_applemusic::ClientConfig {
                            storefront: storefront.clone(),
                            language: language.clone(),
                            ..Default::default()
                        };
                        let client = am_applemusic::AppleClient::new(client_config)
                            .map_err(|e| e.to_string())?;
                        client.sign_in().await.map_err(|e| e.to_string())?;
                        client.set_user_token(cookie.clone());
                        let info = am_applemusic::account::validate(&client)
                            .await
                            .map_err(|e| e.to_string())?;
                        // The account can belong to a different storefront than the
                        // configured one; rebuild the client so catalog requests and
                        // the account cookie use the storefront Apple just reported.
                        let client = if info.storefront != storefront.0 {
                            let rebuilt =
                                am_applemusic::AppleClient::new(am_applemusic::ClientConfig {
                                    storefront: am_core::Storefront::new(info.storefront.clone()),
                                    language,
                                    ..Default::default()
                                })
                                .map_err(|e| e.to_string())?;
                            rebuilt.set_credentials(client.credentials());
                            rebuilt
                        } else {
                            client
                        };

                        let mut session = am_applemusic::Session::new(
                            cookie,
                            client.credentials().developer_token,
                        );
                        session.storefront = Some(info.storefront.clone());
                        session.store = pending_store.or(previous_store);
                        store.save(&session).map_err(|e| e.to_string())?;

                        Ok::<Box<ConnectedAccount>, String>(Box::new(ConnectedAccount {
                            client: Some(Arc::new(client)),
                            storefront: info.storefront,
                            failure: None,
                        }))
                    },
                    |result| match result {
                        Ok(account) => Message::AccountConnected(account),
                        Err(e) => Message::AccountConnected(Box::new(ConnectedAccount::failed(e))),
                    },
                );
            }
            Message::AccountConnected(payload) => {
                self.account_busy = false;
                self.playlists.clear();
                let mut reload = Task::none();
                match payload.failure.clone() {
                    Some(reason) => {
                        self.account_note = None;
                        self.error = Some(format!("accesso non riuscito: {reason}"));
                    }
                    None => {
                        *self.services.apple.write() = payload.client.clone();
                        *self.services.storefront.lock() =
                            am_core::Storefront::new(payload.storefront.clone());
                        self.account_note =
                            Some(format!("connesso · storefront {}", payload.storefront));
                        self.status = Some("Account connesso".into());
                        self.cookie_input.clear();
                        reload = Task::done(Message::LoadPlaylists);
                    }
                }
                return reload;
            }
            Message::DisconnectAccount => {
                *self.services.apple.write() = None;
                let _ = self.services.session.clear();
                // Drop every trace, otherwise the field would offer the old token back.
                self.cookie_input.clear();
                self.account_note = Some("disconnesso: nessuna sessione salvata".into());
                self.status = Some("Sessione rimossa".into());
            }
            Message::LoginEmailChanged(value) => self.login_email = value,
            Message::LoginPasswordChanged(value) => self.login_password = value,
            Message::LoginCodeChanged(value) => self.login_code = value,
            Message::LoginSubmit => {
                let email = self.login_email.trim().to_string();
                let password = self.login_password.clone();
                if email.is_empty() || password.is_empty() {
                    self.error = Some("servono email e password".into());
                    return Task::none();
                }
                self.account_busy = true;
                let data_dir = self.services.paths.data_dir.clone();
                let storefront = self.services.storefront.lock().clone();
                let language = self.config().apple_music.language;
                return Task::perform(
                    async move {
                        login_client(email, password, data_dir, storefront, language)
                            .await?
                            .begin()
                            .await
                            .map_err(|e| e.to_string())
                    },
                    Message::LoginStarted,
                );
            }
            Message::LoginStarted(result) => {
                self.account_busy = false;
                match result {
                    Ok(am_auth::Outcome::Done(signed)) => {
                        self.login_password.clear();
                        self.login_code.clear();
                        self.pending_2fa = None;
                        if let Some(country) =
                            am_auth::catalog_storefront(signed.storefront.as_deref())
                        {
                            *self.services.storefront.lock() = am_core::Storefront::new(country);
                        }
                        if let Some(warning) = &signed.store_warning {
                            tracing::warn!(%warning, "login Store con ripiego");
                        }
                        self.error = signed
                            .store_warning
                            .map(|warning| format!("Accesso riuscito, ma {warning}"));
                        self.pending_store = signed.store;
                        self.cookie_input = signed.media_user_token;
                        return Task::done(Message::ConnectAccount);
                    }
                    Ok(am_auth::Outcome::NeedsSetup(step)) => {
                        self.pending_2fa = None;
                        self.error = Some(format!(
                            "Apple chiede un passaggio di configurazione del dispositivo ({step})"
                        ));
                    }
                    Ok(am_auth::Outcome::TwoFactor(pending)) => {
                        self.pending_2fa = Some(pending);
                        self.status = Some("inserisci il codice a due fattori".into());
                    }
                    Err(error) => {
                        self.pending_2fa = None;
                        tracing::warn!(%error, "login fallito");
                        self.error = Some(error);
                    }
                }
            }
            Message::LoginCodeSubmit => {
                let Some(pending) = self.pending_2fa.clone() else {
                    return Task::none();
                };
                let email = self.login_email.trim().to_string();
                let password = self.login_password.clone();
                let code = self.login_code.trim().to_string();
                if code.is_empty() {
                    return Task::none();
                }
                self.account_busy = true;
                let data_dir = self.services.paths.data_dir.clone();
                let storefront = self.services.storefront.lock().clone();
                let language = self.config().apple_music.language;
                return Task::perform(
                    async move {
                        login_client(email, password, data_dir, storefront, language)
                            .await?
                            .verify(pending, &code)
                            .await
                            .map(am_auth::Outcome::Done)
                            .map_err(|e| e.to_string())
                    },
                    Message::LoginStarted,
                );
            }
            Message::KeysPressed(keys) => {
                for key in keys {
                    match key.as_str() {
                        "space" => return Task::done(Message::TogglePlay),
                        "n" => return Task::done(Message::Next),
                        "p" => return Task::done(Message::Previous),
                        "escape" => return Task::done(Message::Back),
                        "+" => {
                            let volume = (self.volume + 0.05).min(1.0);
                            return Task::done(Message::SetVolume(volume));
                        }
                        "-" => {
                            let volume = (self.volume - 0.05).max(0.0);
                            return Task::done(Message::SetVolume(volume));
                        }
                        "left" => {
                            let target = self.position_ms().saturating_sub(5_000);
                            return Task::done(Message::Seek(target as f32));
                        }
                        "right" => {
                            let duration = self.duration_ms().unwrap_or(0);
                            let target =
                                (self.position_ms() + 5_000).min(duration.saturating_sub(1));
                            return Task::done(Message::Seek(target as f32));
                        }
                        _ => {}
                    }
                }
            }
        }
        Task::none()
    }

    fn apply_engine_event(&mut self, event: Event) {
        match event {
            Event::TransportChanged(transport) => self.transport = transport,
            Event::Position {
                position_ms,
                duration_ms,
            } => {
                if self.scrubbing.is_none() {
                    self.position_ms = position_ms;
                }
                self.duration_ms = duration_ms;
            }
            Event::Prepared { quality, path, .. } => {
                self.path = path;
                self.path.source = Some(quality);
            }
            Event::Stats {
                quality,
                sink_format,
                bit_perfect,
                ring_bytes,
                consumed_frames,
                underruns,
                frames_written,
                volume,
            } => {
                self.stats = Some(LiveStats {
                    source: quality,
                    sink: sink_format,
                    bit_perfect,
                    ring_bytes,
                    consumed_frames,
                    underruns,
                    frames_written,
                    volume,
                });
            }
            Event::TrackEnded => match self.repeat {
                Repeat::One => {
                    if let Some(track) = self.now.clone() {
                        let _ = self.play(track);
                    }
                }
                _ => {
                    if self.queue_index + 1 < self.queue.len() {
                        let _ = self.update(Message::Next);
                    } else {
                        self.transport = Transport::Ended;
                    }
                }
            },
            Event::Warning(text) => self.status = Some(text),
            Event::Error(text) => self.error = Some(text),
        }
    }

    /// Starts a track, resolving an Apple stream first when needed.
    fn play(&mut self, track: Track) -> Task<Message> {
        self.now = Some(track.clone());
        self.position_ms = 0;
        self.duration_ms = track.duration_ms;
        self.path = PathReport::empty();
        let art = self.load_artwork(track.artwork.clone().as_ref());
        if track.has_lyrics && !am_catalog::is_local(track.id.as_str()) {
            let _ = self.update(Message::LoadLyrics(track.id.0.clone()));
        }
        if let Some(row) = am_catalog::local_row(track.id.as_str()) {
            let catalog = self.services.catalog.clone_refs();
            let load = Task::perform(
                async move { catalog.local_path(row).await.map_err(|e| e.to_string()) },
                move |result| match result {
                    Ok(path) => Message::LocalPathReady {
                        track: Box::new(track.clone()),
                        path,
                    },
                    Err(error) => Message::TrackFailed {
                        track: Box::new(track.clone()),
                        error,
                    },
                },
            );
            return Task::batch([art, load]);
        }
        let apple = self.services.apple.read().clone();
        let keys = self.services.key_source.clone();
        let ram_cache = self.services.ram_cache.clone();
        let Some(apple) = apple else {
            self.error = Some("Apple Music non è connesso".into());
            return Task::none();
        };
        let slot = SourceSlot::new();
        let slot_in = slot.clone();
        let load = Task::perform(
            async move {
                let source = am_applemusic::AppleTrackSource::open(
                    &apple,
                    track.id.as_str(),
                    keys.clone(),
                    None,
                    true,
                    None,
                    Some(ram_cache),
                )
                .await;
                match source {
                    Ok(source) => {
                        slot_in.put(Box::new(source));
                        Message::TrackReady {
                            track: Box::new(track),
                            source: slot,
                        }
                    }
                    Err(e) => Message::TrackFailed {
                        track: Box::new(track),
                        error: e.to_string(),
                    },
                }
            },
            |message| message,
        );
        Task::batch([art, load])
    }

    /// Resolves the real quality of `ids` in the background, a few at a time.
    ///
    /// Search results start with no measured quality: badges only appear once Apple's
    /// manifest has actually been read, never from a guess.
    fn probe_qualities(&mut self, ids: Vec<String>) -> Task<Message> {
        let Some(client) = self.services.apple.read().clone() else {
            return Task::none();
        };
        let pending: Vec<String> = ids
            .into_iter()
            .filter(|id| !self.quality_hint.contains_key(id))
            .collect();
        if pending.is_empty() {
            return Task::none();
        }
        let concurrency = 6;
        Task::perform(
            async move {
                use futures_util::stream::StreamExt;
                let results = futures_util::stream::iter(pending.into_iter().map(move |id| {
                    let client = client.clone();
                    async move {
                        let qualities = am_applemusic::account::available_qualities(&client, &id)
                            .await
                            .unwrap_or_default();
                        (id, QualityTier::from_source(qualities.first()))
                    }
                }))
                .buffer_unordered(concurrency)
                .collect::<Vec<_>>()
                .await;
                results
            },
            Message::QualitiesLoaded,
        )
    }

    /// Starts loading artwork in the background; already-cached urls are skipped.
    fn load_artwork(&mut self, artwork: Option<&Artwork>) -> Task<Message> {
        let Some(artwork) = artwork else {
            return Task::none();
        };
        let url = artwork.sized(512);
        if self.artwork.contains_key(&url) {
            return Task::none();
        }
        Task::perform(
            async move {
                let bytes = match reqwest::get(&url).await {
                    Ok(response) => response
                        .bytes()
                        .await
                        .map(|b| b.to_vec())
                        .unwrap_or_default(),
                    Err(_) => Vec::new(),
                };
                (url, bytes)
            },
            |(url, bytes)| Message::ArtworkLoaded { url, bytes },
        )
    }

    fn tier(&self) -> QualityTier {
        QualityTier::from_source(self.path.source.as_ref())
    }

    /// Sends a message through the real update loop, for tests and automation.
    pub fn dispatch(&mut self, message: Message) -> Task<Message> {
        self.update(message)
    }

    /// Current position in milliseconds (scrub cursor included).
    pub fn position(&self) -> u64 {
        self.position_ms()
    }

    /// Transport state, for tests.
    pub fn transport_state(&self) -> Transport {
        self.transport
    }

    /// Tier to badge a track with: the measured one, or the hint read from its manifest.
    pub(crate) fn tier_of(&self, track: &Track) -> QualityTier {
        let measured = track.tier();
        if measured != QualityTier::Unknown {
            return measured;
        }
        self.quality_hint
            .get(track.id.as_str())
            .copied()
            .unwrap_or(QualityTier::Unknown)
    }

    pub(crate) fn folder_input(&self) -> &str {
        &self.folder_input
    }

    /// Debug panel on or off.
    pub(crate) fn login_email(&self) -> &str {
        &self.login_email
    }

    pub(crate) fn login_password(&self) -> &str {
        &self.login_password
    }

    pub(crate) fn login_code(&self) -> &str {
        &self.login_code
    }

    pub(crate) fn awaiting_code(&self) -> bool {
        self.pending_2fa.is_some()
    }

    pub(crate) fn playlists(&self) -> &[am_core::Playlist] {
        &self.playlists
    }

    pub(crate) fn debug(&self) -> bool {
        self.debug
    }

    /// Latest live numbers, when the debug panel is on.
    pub(crate) fn stats(&self) -> Option<&LiveStats> {
        self.stats.as_ref()
    }

    // -- view ------------------------------------------------------------

    fn view(&self) -> Element<'_, Message> {
        let content = match &self.screen {
            Screen::Home => views::home(self),
            Screen::Browse => views::browse(self),
            Screen::Search => views::search(self),
            Screen::Library => views::library(self),
            Screen::Album(_) => views::detail(self, true),
            Screen::Playlist(_) => views::detail(self, false),
            Screen::Artist(_) => views::artist(self),
            Screen::Queue => views::queue(self),
            Screen::Lyrics => views::lyrics(self),
            Screen::Settings => views::settings(self),
            Screen::Devices => views::devices(self),
            Screen::Diagnostics => views::diagnostics(self),
            Screen::Account => views::account(self),
            Screen::FullPlayer => views::full_player(self),
        };

        let body: Element<Message> = if matches!(self.screen, Screen::FullPlayer) {
            content
        } else {
            row![
                views::sidebar(self),
                container(content)
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .padding(24)
            ]
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
        };

        let mut page = column![container(body).height(Length::Fill)];
        if let Some(status) = &self.status {
            page = page.push(views::status_bar(status, false));
        }
        if let Some(error) = &self.error {
            page = page.push(views::status_bar(error, true));
        }
        if !matches!(self.screen, Screen::FullPlayer) {
            page = page.push(views::player_bar(self));
        }
        container(page)
            .style(theme::page)
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    fn subscription(&self) -> Subscription<Message> {
        Subscription::batch([
            iced::time::every(Duration::from_millis(80)).map(|_| Message::Tick),
            iced::keyboard::on_key_press(|key, _modifiers| {
                use iced::keyboard::Key;
                Some(Message::KeysPressed(vec![match key {
                    Key::Named(iced::keyboard::key::Named::Space) => "space".into(),
                    Key::Named(iced::keyboard::key::Named::Escape) => "escape".into(),
                    Key::Named(iced::keyboard::key::Named::ArrowLeft) => "left".into(),
                    Key::Named(iced::keyboard::key::Named::ArrowRight) => "right".into(),
                    Key::Character(c) => c.to_lowercase(),
                    _ => return None,
                }]))
            }),
        ])
    }
}

/// Maps the configured profile string.
fn profile_from(name: &str) -> Profile {
    match name.to_ascii_lowercase().as_str() {
        "smooth" => Profile::Smooth,
        "dj" => Profile::Dj,
        "harmonic" => Profile::Harmonic,
        "energetic" => Profile::Energetic,
        _ => Profile::Intelligent,
    }
}

/// Rounds a float millisecond value into `u64`.
fn f32_to_ms(value: f32) -> u64 {
    value.max(0.0).round() as u64
}

async fn load_library(catalog: Catalog, _db: am_db::Db) -> LibrarySnapshot {
    let tracks = catalog.local_tracks().await.unwrap_or_default();
    let albums = catalog.local_albums().await.unwrap_or_default();
    let artists = catalog.local_artists().await.unwrap_or_default();
    LibrarySnapshot {
        tracks,
        albums,
        artists,
        playlists: Vec::new(),
        local_folders: Vec::new(),
    }
}

/// Starts the UI. `services` is shared with the app shell.
pub fn run(services: Arc<Services>) -> iced::Result {
    iced::application(|_: &App| theme::title().to_string(), App::update, App::view)
        .theme(|app: &App| theme::theme(app.dark))
        .subscription(App::subscription)
        .window_size((1200.0, 780.0))
        .run_with(move || App::new(services))
}

// Small helpers used by the views.
impl App {
    pub(crate) fn screen(&self) -> &Screen {
        &self.screen
    }

    pub(crate) fn library(&self) -> &LibrarySnapshot {
        &self.library
    }

    pub(crate) fn results(&self) -> Option<&SearchResults> {
        self.results.as_ref()
    }

    pub(crate) fn detail(&self) -> (&str, &[Track]) {
        (&self.detail_title, &self.detail_tracks)
    }

    pub(crate) fn now(&self) -> Option<&Track> {
        self.now.as_ref()
    }

    pub(crate) fn transport(&self) -> Transport {
        self.transport
    }

    pub(crate) fn position_ms(&self) -> u64 {
        self.scrubbing.map(f32_to_ms).unwrap_or(self.position_ms)
    }

    pub(crate) fn duration_ms(&self) -> Option<u64> {
        self.duration_ms
            .or(self.now.as_ref().and_then(|t| t.duration_ms))
    }

    pub(crate) fn volume(&self) -> f32 {
        self.volume
    }

    pub(crate) fn shuffle(&self) -> bool {
        self.shuffle
    }

    pub(crate) fn repeat(&self) -> Repeat {
        self.repeat
    }

    pub(crate) fn automix(&self) -> bool {
        self.automix
    }

    pub(crate) fn profile(&self) -> Profile {
        self.profile
    }

    pub(crate) fn exclusive(&self) -> bool {
        self.exclusive
    }

    pub(crate) fn dark(&self) -> bool {
        self.dark
    }

    pub(crate) fn path(&self) -> &PathReport {
        &self.path
    }

    pub(crate) fn devices(&self) -> &[DeviceInfo] {
        &self.devices
    }

    pub(crate) fn lyrics(&self) -> &[String] {
        &self.lyrics
    }

    pub(crate) fn queue(&self) -> &[Track] {
        &self.queue
    }

    pub(crate) fn search_term(&self) -> &str {
        &self.search
    }

    pub(crate) fn artwork_for(&self, artwork: Option<&Artwork>) -> Option<image::Handle> {
        let url = artwork?.sized(512);
        self.artwork.get(&url).cloned()
    }

    pub(crate) fn config(&self) -> Config {
        self.services.config.lock().clone()
    }

    pub(crate) fn platform(&self) -> &PlatformInfo {
        &self.services.platform
    }

    pub(crate) fn progress(&self) -> Option<(u64, Option<u64>)> {
        self.progress
    }

    pub(crate) fn history_len(&self) -> usize {
        self.history.len()
    }

    pub(crate) fn account_busy(&self) -> bool {
        self.account_busy
    }

    pub(crate) fn account_note(&self) -> Option<&str> {
        self.account_note.as_deref()
    }

    pub(crate) fn connected(&self) -> bool {
        self.services.apple.read().is_some() && self.services.session.load().is_some()
    }
}

/// Builds the sign-in client the way the CLI does: device state, store device, store
/// session fallback, and a developer token as the assertion for the music token.
async fn login_client(
    email: String,
    password: String,
    data_dir: std::path::PathBuf,
    storefront: am_core::Storefront,
    language: String,
) -> Result<am_auth::SignIn, String> {
    let report = am_auth::provision::ensure_device_state(&data_dir)
        .await
        .map_err(|error| format!("preparazione dispositivo non riuscita: {error}"))?;
    if report.windows_provisioned || report.store_provisioned {
        tracing::info!(
            windows = report.windows_provisioned,
            store = report.store_provisioned,
            "profili ADI preparati"
        );
    }
    let state = std::fs::read_to_string(data_dir.join("auth_device.json"))
        .map_err(|_| "stato del dispositivo mancante".to_string())?;
    let device = am_auth::adi::State::from_json(&state).map_err(|e| e.to_string())?;
    let mut sign_in = am_auth::SignIn::new(email, password)
        .map_err(|e| e.to_string())?
        .with_device(device);
    if let Ok(text) = std::fs::read_to_string(data_dir.join("store_device.json")) {
        if let Ok(store) = am_auth::adi::State::from_json(&text) {
            sign_in = sign_in.with_store_device(store);
        }
    }
    let saved = am_applemusic::SessionStore::new(data_dir.join("session.json")).load();
    if let Some(store_session) = saved.and_then(|session| session.store) {
        sign_in = sign_in.with_store_session(store_session);
    }
    let client_config = am_applemusic::ClientConfig {
        storefront,
        language,
        ..Default::default()
    };
    if let Ok(client) = am_applemusic::AppleClient::new(client_config) {
        let _ = client.sign_in().await;
        let assertion = client.credentials().developer_token;
        if !assertion.is_empty() {
            sign_in = sign_in.with_assertion(assertion);
        }
    }
    Ok(sign_in)
}

/// `Space` between blocks.
pub(crate) fn gap(px: u16) -> Space {
    Space::with_height(Length::Fixed(f32::from(px)))
}

/// Row spacer.
pub(crate) fn hgap(px: u16) -> Space {
    Space::with_width(Length::Fixed(f32::from(px)))
}

/// Small caption.
pub(crate) fn caption(text_value: impl Into<String>) -> Element<'static, Message> {
    text(text_value.into()).size(12).style(theme::dim).into()
}

/// Section title.
pub(crate) fn heading(text_value: impl Into<String>) -> Element<'static, Message> {
    text(text_value.into()).size(26).into()
}

/// Vertical scroller with consistent padding.
pub(crate) fn scroll<'a>(content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    scrollable(content).height(Length::Fill).into()
}

/// A separator line.
pub(crate) fn rule() -> Element<'static, Message> {
    container(Space::with_height(Length::Fixed(1.0)))
        .width(Length::Fill)
        .style(theme::divider)
        .into()
}
