//! rust-glass desktop interface with Tokio-powered asynchronous tasks.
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
//! Content stays in the foreground while refractive navigation, controls and the
//! mini player float above it. Wide windows use a glass sidebar; compact windows
//! use the native liquid tab bar and keep the mini player above it.

mod artist;
mod artwork_disk;
mod chrome;
mod collections;
mod fonts;
mod glass;
mod glyphs;
mod home;
mod local_editor;
mod playlist_edit;
mod playlist_view;
mod queue;
mod search;
mod song_tone;
mod task;
mod taskbar;
mod theme;
mod track_drag;
mod widgets;

pub(crate) use collections::{local_playlist_id, Collections};

pub use task::Task;

use std::collections::{HashMap, HashSet};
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
use parking_lot::Mutex;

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

/// Where the animated cover of a song lands once downloaded.
pub type MotionSlot = Arc<Mutex<Option<Vec<u8>>>>;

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
    /// Shared connection pool for artwork downloads.
    pub artwork_http: reqwest::Client,
    pub platform: PlatformInfo,
    pub key_source: Arc<dyn am_applemusic::KeySource>,
    /// Shared live switch for slow-connection RAM caching, read by every stream.
    pub ram_cache: Arc<am_applemusic::RamCachePolicy>,
    /// Shared with the catalog, so connecting an account is visible everywhere.
    pub apple: Arc<parking_lot::RwLock<Option<Arc<am_applemusic::AppleClient>>>>,
    pub session: am_applemusic::SessionStore,
    pub storefront: Mutex<am_core::Storefront>,
}

pub(crate) const ARTWORK_THUMBNAIL_SIZE: u32 = 256;
/// Large enough for the cards and headers of a scaled display.
pub(crate) const ARTWORK_DETAIL_SIZE: u32 = 800;
const ARTWORK_DOWNLOAD_CONCURRENCY: usize = 8;
const ARTWORK_DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Screen {
    /// The form of a local track.
    ImportTrack,
    Home,
    Browse,
    Search,
    Library,
    Album(String),
    Artist(String),
    RecentlyAdded,
    Favourites,
    History,
    Albums,
    Artists,
    Songs,
    Playlists,
    NewPlaylist,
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

    Editor(local_editor::EditorMessage),
    Back,
    SearchChanged(String),
    SearchSubmitted,
    SearchDone(Result<SearchResults, String>),
    Search(search::SearchMsg),
    QualitiesLoaded(Vec<(String, QualityTier)>),
    LoadPlaylists,
    LoadHome,
    HomeLoaded(Result<Vec<am_applemusic::home::HomeSection>, String>),
    BrowseLoaded(Result<Vec<am_applemusic::browse::BrowseBlock>, String>),
    /// Opens a page of Apple's site in the system browser.
    OpenLink(String),
    HomePage {
        index: usize,
        first: usize,
    },
    PlayStation(String),
    StationLoaded(Result<Vec<Track>, String>),
    PlaylistsLoaded(Result<Vec<am_core::Playlist>, String>),
    RefreshLibrary,
    LibraryLoaded(Box<LibrarySnapshot>),
    OpenAlbum(String),
    LoadTrackLinks(String),
    TrackLinksLoaded {
        id: String,
        result: Result<am_applemusic::client::SongLinks, String>,
    },
    ArtistLoaded {
        name: String,
        result: Result<Box<am_applemusic::artist::ArtistPage>, String>,
    },
    /// First card shown of one row of an artist page.
    ArtistRow {
        artist: String,
        row: usize,
        first: usize,
    },
    /// Shows or hides what the "i" of an artist page tells.
    ArtistInfo(String),
    OpenWeb(String),
    OpenArtistPage {
        id: String,
        name: String,
    },
    AlbumLoaded(Result<(Album, Vec<Track>), String>),
    OpenPlaylist(String),
    PlaylistLoaded {
        id: String,
        result: Result<(Playlist, Vec<Track>, Option<String>), String>,
    },
    LoadPlaylistPage {
        generation: u64,
        id: String,
        next: String,
    },
    PlaylistPageLoaded {
        generation: u64,
        id: String,
        result: Result<(Vec<Track>, Option<String>), String>,
    },
    PlayTrack(Box<Track>),
    PlayTracks {
        tracks: Vec<Track>,
        start: usize,
    },
    QueueAdd(Vec<Track>),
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
    PlayShuffled(Vec<Track>),
    CycleRepeat,
    ToggleAutomix,
    SetProfile(Profile),
    ToggleExclusive,
    ToggleTheme,
    LoadDevices,
    DevicesLoaded(Result<Vec<DeviceInfo>, String>),
    SelectDevice(String),
    LoadLyrics(String),
    LyricsLoaded(Result<Vec<am_applemusic::lyrics::LyricLine>, String>),
    Tick,
    Engine(Event),
    ScrubberMoved(f32),
    ToggleDiagnostics,
    ScanLibrary,
    Scanned(Result<String, String>),
    ImportFolder,
    FolderPicked(Option<PathBuf>),
    FolderChanged(String),
    PrefetchArtworks(Vec<Artwork>),
    ArtworkLoaded {
        url: String,
        bytes: Vec<u8>,
    },
    ArtworksLoaded(Vec<(String, Vec<u8>)>),
    /// The interface freed these images; they can be loaded again.
    ArtworksEvicted(Vec<String>),
    /// Downloads the animated cover of a song into the slot.
    LoadMotion(String, MotionSlot),
    /// The animated cover of a card: its key and the width wanted.
    LoadCardMotion(String, u32, MotionSlot),
    /// The large version of one cover.
    LoadArtwork(Artwork),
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
    LoadCollections,
    CollectionsLoaded(Result<Box<Collections>, String>),
    ToggleFavourite(Box<Track>),
    OpenArtist(String),
    /// The artist clicked on a track row: looked up by the song id.
    OpenTrackArtist {
        id: String,
        name: String,
    },
    PlaylistNameChanged(String),
    SetPlaylistSort(String, playlist_view::PlaylistSort),
    CreatePlaylist,
    PlaylistCreated(Result<i64, String>),
    AddToPlaylist {
        playlist: i64,
        track: Box<Track>,
    },
    /// Uploads a local track's file into the cloud library and, when the
    /// upload lands, adds it to the account playlist named here.
    UploadToCloudThenAdd {
        playlist: Option<String>,
        track: Box<Track>,
    },
    TrackUploadFinished {
        id: String,
        playlist: Option<String>,
        track: Box<Track>,
        result: Result<(), String>,
    },
    PlaylistEdit(playlist_edit::PlaylistEdit),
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

/// Failed tracks skipped in a row before playback stops.
const MAX_CONSECUTIVE_SKIPS: u32 = 3;

/// State of a local track whose file is being loaded in the cloud library.
#[derive(Debug, Clone, Copy)]
enum UploadPhase {
    /// The Genius Fiber conversation is running.
    Running,
    /// The server took the track in; the checkmark stays a few seconds.
    Done(std::time::Instant),
}

pub struct App {
    home: home::Home,
    artists: artist::Artists,
    services: Arc<Services>,
    screen: Screen,
    history: Vec<Screen>,
    search: String,
    results: Option<SearchResults>,
    search_state: search::SearchState,
    playlists: Vec<am_core::Playlist>,
    library: LibrarySnapshot,
    detail_tracks: Vec<Track>,
    detail_title: String,
    /// Catalog ids behind the names of the current track.
    track_links: Option<(String, am_applemusic::client::SongLinks)>,
    detail_loading: bool,
    /// Size of the open playlist as Apple reports it, before every track is here.
    detail_total: Option<u32>,
    /// Playlist whose tracks `detail_tracks` holds, on screen or not.
    detail_owner: Option<String>,
    /// Changes when the list is replaced, so older page requests are dropped.
    detail_generation: u64,
    /// The open playlist: description and the facts under its tracks.
    detail_playlist: Option<am_core::Playlist>,
    queue: Vec<Track>,
    queue_index: usize,
    /// Failed tracks skipped since one last played to its end or was chosen by hand.
    skipped: u32,
    now: Option<Track>,
    transport: Transport,
    position_ms: u64,
    duration_ms: Option<u64>,
    scrubbing: Option<f32>,
    volume: f32,
    debug: bool,
    stats: Option<LiveStats>,
    shuffle: bool,
    /// The queue in its own order, while shuffle is on.
    unshuffled: Option<Vec<Track>>,
    repeat: Repeat,
    automix: bool,
    profile: Profile,
    exclusive: bool,
    dark: bool,
    path: PathReport,
    devices: Vec<DeviceInfo>,
    lyrics: Vec<am_applemusic::lyrics::LyricLine>,
    /// Apple answered that the current song has no lyrics.
    lyrics_missing: bool,
    /// Addresses whose image the interface already holds.
    artwork_loaded: HashSet<String>,
    recently_added: Vec<Track>,
    artwork_pending: HashSet<String>,
    detail_artwork: Option<Artwork>,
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
    pending_store_windows: Option<am_auth::store::StoreSession>,
    account_busy: bool,
    account_note: Option<String>,
    folder_input: String,
    /// Measured tier per track id, filled in the background after a search.
    quality_hint: HashMap<String, QualityTier>,
    favourites: Vec<Track>,
    favourite_ids: HashSet<String>,
    /// Recently played tracks, newest first.
    played: Vec<Track>,
    local_playlists: Vec<am_db::Playlist>,
    /// Local tracks on their way to (or just arrived in) the cloud library.
    uploads: std::collections::HashMap<String, UploadPhase>,
    local_covers: HashMap<i64, Artwork>,
    local_editor: local_editor::LocalEditor,
    playlist_name: String,
    /// What `config.toml` last received, to write it only when a setting changes.
    saved_config: String,
}

impl App {
    pub fn new(services: Arc<Services>) -> (Self, Task<Message>) {
        let config = services.config.lock().clone();
        let covers = services.paths.artwork_cache.clone();
        std::thread::spawn(move || artwork_disk::prune(&covers, artwork_disk::LIMIT));
        let app = Self {
            home: Default::default(),
            artists: Default::default(),
            services,
            screen: Screen::Home,
            history: Vec::new(),
            search: String::new(),
            results: None,
            search_state: Default::default(),
            playlists: Vec::new(),
            library: LibrarySnapshot::default(),
            detail_tracks: Vec::new(),
            detail_title: String::new(),
            track_links: None,
            detail_loading: false,
            detail_total: None,
            detail_owner: None,
            detail_generation: 0,
            detail_playlist: None,
            queue: Vec::new(),
            queue_index: 0,
            skipped: 0,
            now: None,
            transport: Transport::Idle,
            position_ms: 0,
            duration_ms: None,
            scrubbing: None,
            volume: config.audio.volume,
            debug: config.ui.debug,
            stats: None,
            shuffle: false,
            unshuffled: None,
            repeat: Repeat::Off,
            automix: config.automix.enabled,
            profile: profile_from(&config.automix.profile),
            exclusive: config.audio.output_mode == am_config::OutputMode::Exclusive,
            dark: config.ui.dark,
            path: PathReport::empty(),
            devices: Vec::new(),
            lyrics: Vec::new(),
            lyrics_missing: false,
            artwork_loaded: HashSet::new(),
            recently_added: Vec::new(),
            artwork_pending: HashSet::new(),
            detail_artwork: None,
            status: None,
            error: None,
            progress: None,
            cookie_input: String::new(),
            login_email: String::new(),
            login_password: String::new(),
            login_code: String::new(),
            pending_2fa: None,
            pending_store: None,
            pending_store_windows: None,
            account_busy: false,
            account_note: None,
            folder_input: String::new(),
            quality_hint: HashMap::new(),
            favourites: Vec::new(),
            favourite_ids: HashSet::new(),
            played: Vec::new(),
            local_playlists: Vec::new(),
            uploads: std::collections::HashMap::new(),
            local_covers: HashMap::new(),
            local_editor: Default::default(),
            playlist_name: String::new(),
            saved_config: format!("{config:?}"),
        };
        (
            app,
            Task::batch([
                Task::done(Message::RefreshLibrary),
                Task::done(Message::LoadDevices),
                Task::done(Message::LoadHome),
            ]),
        )
    }

    /// Writes the settings to disk as soon as they differ from the last write.
    /// Runs on every tick, so dragging a slider costs one write per tick at most.
    pub(crate) fn save_config_if_changed(&mut self) {
        let config = self.services.config.lock().clone();
        let snapshot = format!("{config:?}");
        if snapshot == self.saved_config {
            return;
        }
        // Recorded even on failure, so one bad write is not retried every tick.
        self.saved_config = snapshot;
        let path = &self.services.paths.config_file;
        // A file that does not parse was loaded as defaults: keep a copy of it.
        if path.exists() && am_config::Config::load_strict(path).is_err() {
            if let Err(error) = std::fs::copy(path, path.with_extension("toml.bak")) {
                self.error = Some(format!("Impostazioni non salvate: {error}"));
                return;
            }
        }
        if let Err(error) = config.save(path) {
            self.error = Some(format!("Impostazioni non salvate: {error}"));
        }
    }

    fn navigate(&mut self, screen: Screen) -> Task<Message> {
        if self.screen == screen {
            return Task::none();
        }
        // Opened from the menu, the form does not show the track edited before.
        if screen == Screen::ImportTrack && self.local_editor.editing {
            self.local_editor = Default::default();
        }
        self.history.push(self.screen.clone());
        self.screen = screen.clone();
        match screen {
            Screen::Library
            | Screen::RecentlyAdded
            | Screen::Albums
            | Screen::Artists
            | Screen::Songs => Task::done(Message::RefreshLibrary),
            Screen::Favourites | Screen::History | Screen::Playlists => {
                Task::done(Message::LoadCollections)
            }
            Screen::Devices => Task::done(Message::LoadDevices),
            Screen::Search => Task::done(Message::Search(search::SearchMsg::LoadCategories)),
            _ => Task::none(),
        }
    }

    fn back(&mut self) {
        if let Some(previous) = self.history.pop() {
            self.screen = previous;
        }
    }

    /// Makes `owner` the playlist being loaded and drops older page requests.
    fn replace_detail(&mut self, owner: Option<String>) {
        self.detail_owner = owner;
        self.detail_generation += 1;
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Navigate(screen) => {
                if matches!(screen, Screen::Browse) {
                    let task = self.navigate(screen);
                    return Task::batch([task, self.load_browse()]);
                }
                if matches!(screen, Screen::Home) {
                    let task = self.navigate(screen);
                    return Task::batch([
                        task,
                        Task::done(Message::LoadPlaylists),
                        Task::done(Message::LoadHome),
                    ]);
                }
                return self.navigate(screen);
            }
            Message::Back => self.back(),
            Message::Editor(message) => return self.update_local_editor(message),

            Message::UploadToCloudThenAdd { playlist, track } => {
                self.uploads.insert(track.id.0.clone(), UploadPhase::Running);
                self.status = Some(format!(
                    "Carico «{}» nella libreria cloud…",
                    track.title
                ));
                let catalog = self.services.catalog.clone_refs();
                let data_dir = self.services.paths.data_dir.clone();
                let local_id = track.id.0.clone();
                return Task::perform(
                    async move {
                        // Il gemello restituito ha l'id di libreria (`i.…`)
                        // quando Apple ha già preso il brano.
                        match catalog.upload_track_to_cloud(&track, &data_dir).await {
                            Ok(cloud) => (Box::new(cloud), playlist, Ok(())),
                            Err(error) => (track, playlist, Err(error.to_string())),
                        }
                    },
                    |(track, playlist, result)| Message::TrackUploadFinished {
                        id: local_id,
                        playlist,
                        track,
                        result,
                    },
                );
            }
            Message::TrackUploadFinished {
                id,
                playlist,
                track,
                result,
            } => {
                match result {
                    Ok(()) => {
                        // Un gemello con id di libreria (`i.…`) significa che
                        // Apple ha già il brano: si comporta come un normale.
                        let cloud_twin = track.id.0 != id;
                        self.uploads
                            .insert(id.clone(), UploadPhase::Done(std::time::Instant::now()));
                        self.status = Some(if cloud_twin {
                            match &playlist {
                                Some(name) => format!(
                                    "«{}» è nella libreria cloud e in «{}»",
                                    track.title, name
                                ),
                                None => format!(
                                    "«{}» è nella libreria cloud: trattato come un brano normale",
                                    track.title
                                ),
                            }
                        } else {
                            format!(
                                "«{}» inviato: sarà tra i Brani libreria quando Apple avrà finito di elaborarlo",
                                track.title
                            )
                        });
                        if let Some(playlist) = playlist {
                            if cloud_twin {
                                return self.update_playlist_edit(
                                    playlist_edit::PlaylistEdit::AddToAccount { playlist, track },
                                );
                            }
                        }
                    }
                    Err(error) => {
                        self.uploads.remove(&id);
                        self.error = Some(error);
                    }
                }
            }
            Message::PlaylistEdit(message) => return self.update_playlist_edit(message),
            message @ (Message::LoadCollections
            | Message::CollectionsLoaded(_)
            | Message::ToggleFavourite(_)
            | Message::OpenArtist(_)
            | Message::PlaylistNameChanged(_)
            | Message::CreatePlaylist
            | Message::PlaylistCreated(_)
            | Message::AddToPlaylist { .. }) => return self.update_collections(message),
            Message::DismissStatus => {
                self.status = None;
                self.error = None;
            }
            Message::LoadHome => return self.load_home(),
            Message::HomeLoaded(result) => {
                self.home_loaded(result);
                let artworks: Vec<Artwork> = self
                    .home
                    .sections
                    .iter()
                    .take(2)
                    .flat_map(|section| section.items.iter().take(5))
                    .filter_map(|item| item.artwork.clone())
                    .collect();
                return self.prefetch_artworks(artworks);
            }
            Message::BrowseLoaded(result) => self.browse_loaded(result),
            Message::OpenLink(url) => {
                if let Err(error) = am_platform::open_url(&url) {
                    self.error = Some(error.to_string());
                }
            }
            Message::HomePage { index, first } => {
                self.home.pages.insert(index, first);
            }
            Message::PlayStation(id) => return self.play_station(id),
            Message::StationLoaded(result) => return self.station_loaded(result),
            Message::LoadPlaylists => {
                let catalog = self.services.catalog.clone_refs();
                return Task::perform(
                    async move {
                        catalog
                            .library_playlists(100)
                            .await
                            .map_err(|e| e.to_string())
                    },
                    Message::PlaylistsLoaded,
                );
            }
            Message::PlaylistsLoaded(result) => match result {
                Ok(playlists) => {
                    tracing::info!(count = playlists.len(), "playlist account caricate");
                    let artworks: Vec<Artwork> = playlists
                        .iter()
                        .filter_map(|playlist| playlist.artwork.clone())
                        .collect();
                    self.playlists = playlists;
                    return self.prefetch_artworks(artworks);
                }
                Err(error) => {
                    tracing::error!(%error, "caricamento playlist account fallito");
                    self.error = Some(error);
                }
            },
            Message::SearchChanged(value) => {
                self.search = value;
                return self.suggest();
            }
            Message::Search(message) => return self.update_search(message),
            Message::SearchSubmitted => {
                let term = self.search.trim().to_string();
                if term.is_empty() {
                    return Task::none();
                }
                self.submit_search(&term);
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
                    let mut artworks: Vec<Artwork> = results
                        .tracks
                        .iter()
                        .take(30)
                        .filter_map(|track| track.artwork.clone())
                        .collect();
                    artworks.extend(
                        results
                            .albums
                            .iter()
                            .take(15)
                            .filter_map(|album| album.artwork.clone()),
                    );
                    artworks.extend(
                        results
                            .playlists
                            .iter()
                            .take(10)
                            .filter_map(|playlist| playlist.artwork.clone()),
                    );
                    self.results = Some(results);
                    return Task::batch([
                        self.probe_qualities(ids),
                        self.prefetch_artworks(artworks),
                    ]);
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
            Message::LibraryLoaded(snapshot) => {
                self.library = *snapshot;
                // Local rows are numbered as they are imported: the highest is
                // newest. Sorted here rather than at every frame.
                self.recently_added = self.library.tracks.clone();
                self.recently_added.sort_by_key(|track| {
                    std::cmp::Reverse(am_catalog::local_row(track.id.as_str()))
                });
            }
            Message::LoadTrackLinks(id) => {
                if am_catalog::is_local(&id) {
                    return Task::none();
                }
                let catalog = self.services.catalog.clone_refs();
                let track = id.clone();
                return Task::perform(
                    async move { catalog.song_links(&track).await.map_err(|e| e.to_string()) },
                    move |result| Message::TrackLinksLoaded {
                        id: id.clone(),
                        result,
                    },
                );
            }
            Message::TrackLinksLoaded { id, result } => match result {
                Ok(links) => self.track_links = Some((id, links)),
                // The names stay usable through their local fallbacks.
                Err(error) => tracing::warn!(%error, "collegamenti del brano non disponibili"),
            },
            Message::OpenTrackArtist { id, name } => {
                if am_catalog::is_local(&id) {
                    return Task::done(Message::OpenArtist(name));
                }
                let catalog = self.services.catalog.clone_refs();
                return Task::perform(
                    async move { catalog.song_links(&id).await.ok() },
                    move |links| match links.and_then(|l| l.artists.into_iter().next()) {
                        Some((id, name)) => Message::OpenArtistPage { id, name },
                        None => Message::OpenArtist(name.clone()),
                    },
                );
            }
            Message::OpenArtistPage { id, name } => return self.open_artist_page(id, name),
            Message::ArtistLoaded { name, result } => self.artist_loaded(name, result),
            Message::ArtistRow { artist, row, first } => {
                self.artists.first.insert((artist, row), first);
            }
            Message::ArtistInfo(name) => {
                let open = self.artists.info.as_ref() != Some(&name);
                self.artists.info = open.then_some(name);
            }
            Message::OpenWeb(url) => {
                if let Err(error) = am_platform::open_url(&url) {
                    self.error = Some(error.to_string());
                }
            }
            Message::OpenAlbum(id) => {
                self.detail_loading = true;
                self.detail_tracks.clear();
                self.replace_detail(None);
                self.detail_title.clear();
                self.detail_artwork = None;
                self.error = None;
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
                    self.detail_loading = false;
                    self.detail_title = album.title.clone();
                    self.detail_tracks = tracks;
                    self.detail_artwork = album.artwork.clone();
                    return self.load_artwork(album.artwork.as_ref());
                }
                Err(e) => {
                    self.detail_loading = false;
                    self.error = Some(e);
                }
            },
            Message::OpenPlaylist(id) => {
                tracing::info!(playlist_id = %id, "apertura playlist");
                self.detail_loading = true;
                self.detail_tracks.clear();
                self.replace_detail(Some(id.clone()));
                self.detail_artwork = None;
                self.error = None;
                let known = self
                    .playlists
                    .iter()
                    .find(|playlist| playlist.id.0 == id)
                    .or_else(|| {
                        self.results.as_ref().and_then(|results| {
                            results
                                .playlists
                                .iter()
                                .find(|playlist| playlist.id.0 == id)
                        })
                    });
                self.detail_playlist = known.cloned();
                self.detail_title = known
                    .map(|playlist| playlist.name.clone())
                    .unwrap_or_else(|| "Playlist".into());
                self.detail_artwork = known.and_then(|playlist| playlist.artwork.clone());
                if let Some(row) = collections::local_playlist_row(&id) {
                    return self.open_local_playlist(row);
                }
                let catalog = self.services.catalog.clone_refs();
                let result_id = id.clone();
                return Task::batch([
                    self.navigate(Screen::Playlist(id.clone())),
                    Task::perform(
                        async move {
                            catalog
                                .apple_playlist_first_page(&id)
                                .await
                                .map_err(|e| e.to_string())
                        },
                        move |result| Message::PlaylistLoaded {
                            id: result_id,
                            result,
                        },
                    ),
                ]);
            }
            Message::PlaylistLoaded { id, result } => {
                // Kept while the user is elsewhere, or coming back would show
                // a partial list.
                if self.detail_owner.as_deref() != Some(id.as_str()) {
                    return Task::none();
                }
                match result {
                    Ok((playlist, tracks, next)) => {
                        tracing::info!(
                            playlist_id = %id,
                            count = tracks.len(),
                            has_more = next.is_some(),
                            "prima pagina playlist caricata"
                        );
                        self.replace_detail(Some(id.clone()));
                        let generation = self.detail_generation;
                        self.detail_title = playlist.name.clone();
                        self.detail_tracks = tracks;
                        self.detail_total = playlist.track_count;
                        self.detail_artwork = playlist.artwork.clone();
                        self.detail_playlist = Some(playlist.clone());
                        self.detail_loading = next.is_some();
                        let artwork = self.load_artwork(playlist.artwork.as_ref());
                        if let Some(next) = next {
                            return Task::batch([
                                artwork,
                                Task::done(Message::LoadPlaylistPage {
                                    generation,
                                    id,
                                    next,
                                }),
                            ]);
                        }
                        return artwork;
                    }
                    Err(error) => {
                        self.detail_loading = false;
                        tracing::error!(playlist_id = %id, %error, "caricamento playlist fallito");
                        self.error = Some(error);
                    }
                }
            }
            Message::LoadPlaylistPage {
                generation,
                id,
                next,
            } => {
                if generation != self.detail_generation {
                    return Task::none();
                }
                let personal = id.starts_with("p.");
                let catalog = self.services.catalog.clone_refs();
                let total = self.detail_total;
                return Task::perform(
                    async move {
                        catalog
                            .apple_playlist_track_block(&next, total, personal)
                            .await
                            .map_err(|e| e.to_string())
                    },
                    move |result| Message::PlaylistPageLoaded {
                        generation,
                        id,
                        result,
                    },
                );
            }
            Message::PlaylistPageLoaded {
                generation,
                id,
                result,
            } => {
                if generation != self.detail_generation {
                    return Task::none();
                }
                match result {
                    Ok((tracks, next)) => {
                        tracing::info!(
                            playlist_id = %id,
                            count = tracks.len(),
                            has_more = next.is_some(),
                            "pagina playlist aggiunta"
                        );
                        self.detail_tracks.extend(tracks);
                        self.detail_loading = next.is_some();
                        if let Some(next) = next {
                            return Task::done(Message::LoadPlaylistPage {
                                generation,
                                id,
                                next,
                            });
                        }
                    }
                    Err(error) => {
                        self.detail_loading = false;
                        tracing::error!(playlist_id = %id, %error, "pagina playlist fallita");
                        self.error = Some(error);
                    }
                }
            }
            Message::PlayTrack(track) => {
                self.skipped = 0;
                return self.play(*track);
            }
            Message::PlayTracks { tracks, start } => return self.play_tracks(tracks, start),
            Message::PlayShuffled(tracks) => return self.play_shuffled(tracks),
            Message::QueueAdd(tracks) => {
                let count = tracks.len();
                self.enqueue(tracks);
                self.status = Some(if count == 1 {
                    "Brano aggiunto alla coda".into()
                } else {
                    format!("{count} brani aggiunti alla coda")
                });
            }
            Message::TrackReady { track, source } => {
                if let Some(decoded) = source.take() {
                    self.services.engine.load(decoded, true);
                    self.status = Some(format!("Riproduzione: {}", track.title));
                    self.position_ms = 0;
                    let played = self.record_play(&track);
                    self.now = Some(*track);
                    return played;
                }
            }
            Message::LocalPathReady { track, path } => {
                self.services.engine.load_file(path, true);
                self.status = Some(format!("Riproduzione: {}", track.title));
                self.position_ms = 0;
                let played = self.record_play(&track);
                self.now = Some(*track);
                return played;
            }
            Message::TrackFailed { track, error } => {
                // A late answer for a track the user already left changes nothing.
                if self.now.as_ref().is_some_and(|now| now.id == track.id) {
                    return self.skip_failed(&error);
                }
            }
            Message::TogglePlay => match self.transport {
                Transport::Playing => {
                    self.services.engine.pause();
                }
                _ => self.services.engine.play(),
            },
            Message::Pause => self.services.engine.pause(),
            Message::Next => {
                self.skipped = 0;
                if let Some(next) = self.advance() {
                    return self.play(next);
                }
            }
            Message::Previous => {
                self.skipped = 0;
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
            Message::ToggleShuffle => self.toggle_shuffle(),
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
            Message::SetPlaylistSort(id, sort) => self.set_playlist_sort(id, sort),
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
                Ok(lines) => {
                    // An empty list is shown by the lyrics page itself.
                    self.lyrics_missing = lines.is_empty();
                    self.lyrics = lines;
                }
                Err(e) => self.error = Some(e),
            },
            Message::Tick => {
                self.save_config_if_changed();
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
                let mut tasks = Vec::new();
                for event in events {
                    tasks.push(self.apply_engine_event(event));
                }
                return Task::batch(tasks);
            }
            Message::Engine(event) => return self.apply_engine_event(event),
            Message::ToggleDiagnostics => {
                self.services.config.lock().ui.show_diagnostics = true;
                return self.navigate(Screen::Diagnostics);
            }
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
                    self.status = Some(
                        "Incolla il percorso di una cartella nelle impostazioni e premi \
                         «Importa cartella»."
                            .into(),
                    );
                    return self.navigate(Screen::Settings);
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
            Message::PrefetchArtworks(artworks) => return self.prefetch_artworks(artworks),
            Message::ArtworkLoaded { url, bytes } => {
                self.artwork_pending.remove(&url);
                if !bytes.is_empty() {
                    self.artwork_loaded.insert(url);
                }
            }
            Message::ArtworksLoaded(items) => {
                for (url, bytes) in items {
                    self.artwork_pending.remove(&url);
                    if !bytes.is_empty() {
                        self.artwork_loaded.insert(url);
                    }
                }
            }
            Message::LoadMotion(song, slot) => {
                let Some(client) = self.services.apple.read().clone() else {
                    return Task::none();
                };
                return Task::perform(
                    async move {
                        client.motion_video(&song).await.unwrap_or_else(|error| {
                            tracing::warn!(%error, %song, "no animated cover");
                            None
                        })
                    },
                    move |video| {
                        *slot.lock() = Some(video.unwrap_or_default());
                        Message::Tick
                    },
                );
            }
            Message::LoadArtwork(artwork) => return self.load_artwork(Some(&artwork)),
            Message::LoadCardMotion(key, width, slot) => {
                let Some(client) = self.services.apple.read().clone() else {
                    *slot.lock() = Some(Vec::new());
                    return Task::none();
                };
                let dir = self.services.paths.artwork_cache.clone();
                return Task::perform(
                    async move {
                        // Kept on disk with the covers, so scrolling back is free.
                        let name = format!("motion:{width}:{key}");
                        if let Some(video) = artwork_disk::read(&dir, &name).await {
                            return video;
                        }
                        match client.cover_motion(&key, width).await {
                            Ok(Some(video)) => {
                                artwork_disk::write(&dir, &name, &video).await;
                                video
                            }
                            Ok(None) => Vec::new(),
                            Err(error) => {
                                tracing::warn!(%error, %key, "no animated cover");
                                Vec::new()
                            }
                        }
                    },
                    move |video| {
                        *slot.lock() = Some(video);
                        Message::Tick
                    },
                );
            }
            Message::ArtworksEvicted(urls) => {
                for url in urls {
                    self.artwork_loaded.remove(&url);
                }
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
                let data_dir = self.services.paths.data_dir.clone();
                let pending_store = self.pending_store.clone();
                let pending_store_windows = self.pending_store_windows.clone();
                let config = self.config();
                let storefront = self.services.storefront.lock().clone();
                let store = self.services.session.clone();
                let previous_store = store.load().and_then(|session| session.store);
                let previous_windows = store.load().and_then(|session| session.store_windows);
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
                        // La sessione Windows coniata al login (cookie MZFinance)
                        // e' quella che enable/cloud-info e l'upload richiedono.
                        session.store_windows = pending_store_windows.or(previous_windows);
                        store.save(&session).map_err(|e| e.to_string())?;

                        // Rinnova la sessione store Windows solo quando il
                        // login non l'ha gia' coniata coi cookie; un fallimento
                        // non blocca l'accesso.
                        let windows_ready = session
                            .store_windows
                            .as_ref()
                            .map(|w| !w.cookie.as_deref().unwrap_or("").is_empty())
                            .unwrap_or(false);
                        if !windows_ready {
                            if let Err(error) =
                                am_cloudsync::refresh_saved_session(&data_dir).await
                            {
                                tracing::warn!(
                                    %error,
                                    "refresh sessione store Windows non riuscito"
                                );
                            }
                        }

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
                        self.home = Default::default();
                        reload = Task::batch([
                            Task::done(Message::LoadPlaylists),
                            Task::done(Message::LoadHome),
                        ]);
                    }
                }
                return reload;
            }
            Message::DisconnectAccount => {
                self.home = Default::default();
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
                tracing::info!(email = %email, "tentativo di login in corso");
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
                        self.pending_store_windows = signed.store_windows;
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

    /// Applies one engine event and hands back the work it started.
    ///
    /// The returned task must be spawned by the caller: dropping it would leave the
    /// UI on the next track while the engine keeps playing the old one (or nothing).
    fn apply_engine_event(&mut self, event: Event) -> Task<Message> {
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
            Event::TrackEnded => {
                self.skipped = 0;
                match self.repeat {
                    Repeat::One => match self.now.clone() {
                        Some(track) => return self.play(track),
                        None => return Task::none(),
                    },
                    _ => match self.advance() {
                        Some(next) => return self.play(next),
                        None => self.transport = Transport::Ended,
                    },
                }
            }
            Event::Warning(text) => self.status = Some(text),
            Event::Error(text) => self.error = Some(text),
            Event::TrackFailed(reason) => return self.skip_failed(&reason),
            Event::OutputFailed(reason) => {
                tracing::warn!(%reason, "uscita audio non disponibile");
                self.error = Some(reason);
                self.stop_playback();
            }
        }
        Task::none()
    }

    /// Moves past the current track after it failed, giving up after
    /// [`MAX_CONSECUTIVE_SKIPS`] so a systematic fault cannot run down the queue.
    fn skip_failed(&mut self, reason: &str) -> Task<Message> {
        let Some(track) = self.now.clone() else {
            self.error = Some(reason.to_string());
            return Task::none();
        };
        tracing::warn!(track_id = %track.id.0, %reason, "brano non riproducibile");
        self.error = Some(format!("{}: {reason}", track.title));
        if self.skipped < MAX_CONSECUTIVE_SKIPS {
            if let Some(next) = self.queue.get(self.queue_index + 1).cloned() {
                self.skipped += 1;
                self.queue_index += 1;
                return self.play(next);
            }
        } else {
            self.error = Some(format!(
                "Riproduzione interrotta: troppi brani non riproducibili di seguito. {}: {reason}",
                track.title
            ));
        }
        self.skipped = 0;
        self.stop_playback();
        Task::none()
    }

    /// Stops the engine and leaves the queue where it is.
    fn stop_playback(&mut self) {
        self.services.engine.stop();
        self.transport = Transport::Idle;
    }

    /// Starts a track, resolving an Apple stream first when needed.
    fn play(&mut self, track: Track) -> Task<Message> {
        self.now = Some(track.clone());
        self.position_ms = 0;
        self.duration_ms = track.duration_ms;
        self.path = PathReport::empty();
        let art = self.load_artwork(track.artwork.clone().as_ref());
        let lyrics = if track.has_lyrics && !am_catalog::is_local(track.id.as_str()) {
            self.update(Message::LoadLyrics(track.id.0.clone()))
        } else {
            Task::none()
        };
        self.lyrics.clear();
        self.lyrics_missing = false;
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
            return Task::batch([art, lyrics, load]);
        }
        let apple = self.services.apple.read().clone();
        let keys = self.services.key_source.clone();
        let ram_cache = self.services.ram_cache.clone();
        let Some(apple) = apple else {
            self.error = Some("Apple Music non è connesso".into());
            return Task::batch([art, lyrics]);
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
        Task::batch([art, lyrics, load])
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
        let url = artwork.sized(ARTWORK_DETAIL_SIZE);
        if self.artwork_loaded.contains(&url) || self.artwork_pending.contains(&url) {
            return Task::none();
        }
        self.artwork_pending.insert(url.clone());
        let client = self.services.artwork_http.clone();
        let dir = self.services.paths.artwork_cache.clone();
        Task::perform(download_artwork(client, dir, url), |(url, bytes)| {
            Message::ArtworkLoaded { url, bytes }
        })
    }

    /// Loads many thumbnails at once after a search or a playlist refresh.
    fn prefetch_artworks(&mut self, artworks: Vec<Artwork>) -> Task<Message> {
        let mut unique = HashSet::new();
        let urls: Vec<String> = artworks
            .iter()
            .map(|artwork| artwork.sized(ARTWORK_THUMBNAIL_SIZE))
            .filter(|url| {
                !self.artwork_loaded.contains(url)
                    && !self.artwork_pending.contains(url)
                    && unique.insert(url.clone())
            })
            .collect();
        if urls.is_empty() {
            return Task::none();
        }
        self.artwork_pending.extend(urls.iter().cloned());
        let client = self.services.artwork_http.clone();
        let dir = self.services.paths.artwork_cache.clone();
        use futures_util::StreamExt;
        let downloads = futures_util::stream::iter(urls.into_iter().map(move |url| {
            let client = client.clone();
            download_artwork(client, dir.clone(), url)
        }))
        .buffer_unordered(ARTWORK_DOWNLOAD_CONCURRENCY)
        .map(|(url, bytes)| Message::ArtworkLoaded { url, bytes });
        Task::stream(downloads)
    }

    /// Sends a message through the real update loop, for tests and automation.
    pub fn dispatch(&mut self, message: Message) -> Task<Message> {
        self.update(message)
    }

    /// Current position in milliseconds (scrub cursor included).
    pub fn position(&self) -> u64 {
        self.position_ms()
    }

    /// Position of the current track in the queue, for tests.
    pub fn queue_index(&self) -> usize {
        self.queue_index
    }

    /// The track the UI considers current, for tests.
    pub fn now_playing(&self) -> Option<&Track> {
        self.now.as_ref()
    }

    /// The error shown to the user, for tests.
    pub fn error_message(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Transport state, for tests.
    pub fn transport_state(&self) -> Transport {
        self.transport
    }
}

/// Fetches one image without allowing a stalled CDN connection to occupy a worker
/// forever. Failures leave the existing placeholder in place and are retried on the
/// next explicit load instead of poisoning the cache.
async fn download_artwork(client: reqwest::Client, dir: PathBuf, url: String) -> (String, Vec<u8>) {
    // The cover of a local track.
    if let Some(path) = url.strip_prefix("file:") {
        let bytes = tokio::fs::read(path).await.unwrap_or_default();
        return (url, bytes);
    }
    if let Some(bytes) = artwork_disk::read(&dir, &url).await {
        return (url, bytes);
    }
    let result = tokio::time::timeout(ARTWORK_DOWNLOAD_TIMEOUT, async {
        let response = client.get(&url).send().await?.error_for_status()?;
        response.bytes().await
    })
    .await;
    let bytes = match result {
        Ok(Ok(bytes)) => bytes.to_vec(),
        Ok(Err(error)) => {
            tracing::debug!(%url, error = %am_core::error_chain(&error), "artwork download failed");
            Vec::new()
        }
        Err(_) => {
            tracing::debug!(%url, "artwork download timed out");
            Vec::new()
        }
    };
    if !bytes.is_empty() {
        artwork_disk::write(&dir, &url, &bytes).await;
    }
    (url, bytes)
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

/// Starts the rust-glass UI. `services` is shared with the app shell.
pub fn run(services: Arc<Services>) -> Result<(), String> {
    glass::run(services)
}

// Accessors used by the glass frontend.
#[allow(dead_code)]
impl App {
    pub(crate) fn screen(&self) -> &Screen {
        &self.screen
    }

    pub(crate) fn library(&self) -> &LibrarySnapshot {
        &self.library
    }

    /// The upload badge a row of `id` shows now, if any.
    pub(crate) fn upload_badge(&self, id: &str) -> Option<widgets::UploadBadge> {
        match self.uploads.get(id)? {
            UploadPhase::Running => Some(widgets::UploadBadge::Uploading),
            UploadPhase::Done(at) => {
                let fresh = at.elapsed() < std::time::Duration::from_secs(5);
                fresh.then_some(widgets::UploadBadge::Done)
            }
        }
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

    /// Whether the current song has lyrics to show.
    pub(crate) fn lyrics_available(&self) -> bool {
        !self.lyrics_missing
            && self
                .now
                .as_ref()
                .is_some_and(|track| track.has_lyrics && !am_catalog::is_local(track.id.as_str()))
    }

    pub(crate) fn lyrics(&self) -> &[am_applemusic::lyrics::LyricLine] {
        &self.lyrics
    }

    pub(crate) fn detail_artwork(&self) -> Option<&Artwork> {
        self.detail_artwork.as_ref()
    }

    pub(crate) fn queue(&self) -> &[Track] {
        &self.queue
    }

    pub(crate) fn links_for(&self, track: &Track) -> Option<&am_applemusic::client::SongLinks> {
        self.track_links
            .as_ref()
            .filter(|(id, _)| *id == track.id.0)
            .map(|(_, links)| links)
    }

    pub(crate) fn search_term(&self) -> &str {
        &self.search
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
