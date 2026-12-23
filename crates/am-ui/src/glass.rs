use std::cell::RefCell;
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use rust_glass::prelude::*;
use rust_glass::widgets::scroll::{scroll_offset, set_scroll_offset};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use tokio::sync::oneshot;

use crate::chrome::{self, WindowHandle, TITLE_BAR};
use crate::collections::local_playlist_row;
use crate::theme::{self, colors, rounded, spacing, typography, Metrics};
use crate::widgets;
use crate::{
    artwork_cache_key, App, Message, Screen, Services, Task, ARTWORK_DETAIL_SIZE,
    ARTWORK_THUMBNAIL_SIZE,
};
use rust_glass::Waker;

const NAV_ITEMS: [(Icon, &str); 7] = [
    (Icon::Home, "Home"),
    (Icon::Grid, "Scopri"),
    (Icon::Music, "Libreria"),
    (Icon::Flash, "Stazioni"),
    (Icon::Layers, "Coda"),
    (Icon::Search, "Cerca"),
    (Icon::Download, "Scaricate"),
];

struct Genre {
    label: &'static str,
    query: &'static str,
    color: Color,
    icon: Icon,
}

const GENRES: [Genre; 10] = [
    Genre {
        label: "Pop",
        query: "Pop",
        color: colors::CONTENT_PINK,
        icon: Icon::Star,
    },
    Genre {
        label: "Hip-Hop",
        query: "Hip-Hop",
        color: colors::CONTENT_PURPLE,
        icon: Icon::Music,
    },
    Genre {
        label: "Dance",
        query: "Dance Electronic",
        color: colors::CONTENT_BLUE,
        icon: Icon::Flash,
    },
    Genre {
        label: "Rock",
        query: "Rock",
        color: colors::CONTENT_CORAL,
        icon: Icon::Flash,
    },
    Genre {
        label: "Jazz",
        query: "Jazz",
        color: colors::CONTENT_ORANGE,
        icon: Icon::Music,
    },
    Genre {
        label: "Classica",
        query: "Classical",
        color: colors::CONTENT_YELLOW,
        icon: Icon::Layers,
    },
    Genre {
        label: "R&B",
        query: "R&B Soul",
        color: colors::CONTENT_MAGENTA,
        icon: Icon::Heart,
    },
    Genre {
        label: "Chill",
        query: "Chill",
        color: colors::CONTENT_GREEN,
        icon: Icon::Sun,
    },
    Genre {
        label: "Latina",
        query: "Latin",
        color: colors::CONTENT_OLIVE,
        icon: Icon::Music,
    },
    Genre {
        label: "Focus",
        query: "Focus Instrumental",
        color: colors::CONTENT_BLUE,
        icon: Icon::Drop,
    },
];

mod artist;
mod artwork;
mod big_player;
mod card_motion;
mod clock;
mod collections;
mod downloads;
mod glow;
mod home;
mod icons;
mod immersive;
mod local_editor;
mod logo;
mod lyrics;
mod marquee;
mod motion;
mod player;
mod playlists;
mod properties;
mod search;
mod shell;

type SharedApp = Arc<Mutex<App>>;
type SharedWaker = Arc<Mutex<Option<Waker>>>;
type PendingArtwork = Arc<Mutex<Vec<DecodedArtwork>>>;

/// A cover ready for the renderer.
struct DecodedArtwork {
    url: String,
    image: image::RgbaImage,
    backdrop: image::RgbaImage,
    color: Color,
}

fn decode_artwork(url: String, bytes: &[u8]) -> Option<DecodedArtwork> {
    let decoded = image::load_from_memory(bytes).ok()?;
    // `thumbnail` also enlarges, which would cost four times the memory for the
    // small covers.
    // The photo across an artist page is shown far wider than a cover.
    let wide = decoded.width() >= 2 * decoded.height();
    let limit = if wide { 1600 } else { ARTWORK_DETAIL_SIZE };
    let image = if decoded.width() > limit || decoded.height() > limit {
        decoded.thumbnail(limit, limit).to_rgba8()
    } else {
        decoded.to_rgba8()
    };
    let backdrop = lyrics::backdrop(&decoded);
    Some(DecodedArtwork {
        url,
        image,
        color: crate::song_tone::dominant(&backdrop),
        backdrop,
    })
}

/// Decodes away from the interface thread, then asks for a frame.
fn spawn_decode(url: String, bytes: Vec<u8>, pending: &PendingArtwork, waker: &SharedWaker) {
    let (pending, waker) = (pending.clone(), waker.clone());
    tokio::task::spawn_blocking(move || {
        let Some(artwork) = decode_artwork(url, &bytes) else {
            return;
        };
        pending.lock().push(artwork);
        if let Some(waker) = waker.lock().clone() {
            waker.wake();
        }
    });
}

/// The timeline moves under a pixel in this time, so ticks that stay within
/// one step do not redraw the window (it was 12 redraws a second of blur and
/// glass for nothing).
const POSITION_REDRAW_MS: u64 = 250;

fn should_wake_renderer(is_tick: bool, is_account_sync: bool, changed: bool) -> bool {
    changed || (!is_tick && !is_account_sync)
}

fn dispatch_message(
    app: &SharedApp,
    input: &UnboundedSender<Message>,
    waker: &SharedWaker,
    pending_artwork: &PendingArtwork,
    message: Message,
) {
    match &message {
        Message::ArtworkLoaded { url, bytes } => {
            spawn_decode(url.clone(), bytes.clone(), pending_artwork, waker);
        }
        Message::ArtworksLoaded(artworks) => {
            for (url, bytes) in artworks {
                spawn_decode(url.clone(), bytes.clone(), pending_artwork, waker);
            }
        }
        _ => {}
    }

    let is_tick = matches!(&message, Message::Tick);
    let is_account_sync = matches!(&message, Message::AccountSyncLoaded { .. });
    // Progress messages change download state without changing transport or
    // status. Wake the renderer explicitly so bars and spinners stay live.
    let is_download = matches!(
        &message,
        Message::LoadDownloads
            | Message::DownloadsLoaded { .. }
            | Message::DownloadMetadataLoaded(_)
            | Message::DownloadMetadataUpdated(_)
            | Message::DownloadRecordUpdated(_)
            | Message::DownloadTrack(_)
            | Message::DownloadTrackProgress { .. }
            | Message::DownloadFinished { .. }
            | Message::DownloadPlaylist(_)
            | Message::PlaylistDownloadProgress { .. }
            | Message::PlaylistDownloadFinished { .. }
            | Message::RemoveDownload(_)
            | Message::RemoveDownloadFinished { .. }
    );
    let before = {
        let app = app.lock();
        (
            app.transport,
            app.position_ms / POSITION_REDRAW_MS,
            app.status.clone(),
            app.error.clone(),
            app.notification_count(),
        )
    };
    let task = app.lock().update(message);
    let changed = {
        let mut app = app.lock();
        if app.error.as_ref() != before.3.as_ref() {
            if let Some(text) = app.error.clone() {
                app.notify(Icon::Warning, text);
            }
        }
        before
            != (
                app.transport,
                app.position_ms / POSITION_REDRAW_MS,
                app.status.clone(),
                app.error.clone(),
                app.notification_count(),
            )
            || (is_account_sync && app.account_sync_changed)
    };
    // An unchanged account poll must not redraw every cover on screen.
    if is_download || should_wake_renderer(is_tick, is_account_sync, changed) {
        if let Some(waker) = waker.lock().clone() {
            waker.wake();
        }
    }
    task.spawn(input.clone());
}

async fn dispatch_loop(
    app: SharedApp,
    input: UnboundedSender<Message>,
    mut receiver: UnboundedReceiver<Message>,
    waker: SharedWaker,
    pending_artwork: PendingArtwork,
    initial_task: Task<Message>,
    mut shutdown: oneshot::Receiver<()>,
) {
    initial_task.spawn(input.clone());
    let mut ticks = tokio::time::interval_at(
        tokio::time::Instant::now() + Duration::from_millis(80),
        Duration::from_millis(80),
    );

    loop {
        tokio::select! {
            _ = &mut shutdown => {
                // Apply messages that were queued just before the native close
                // event, then collect the final engine position once more.
                let mut drained = 0;
                while drained < 256 {
                    match receiver.try_recv() {
                        Ok(message) => dispatch_message(
                            &app,
                            &input,
                            &waker,
                            &pending_artwork,
                            message,
                        ),
                        Err(_) => break,
                    }
                    drained += 1;
                }
                dispatch_message(
                    &app,
                    &input,
                    &waker,
                    &pending_artwork,
                    Message::Tick,
                );
                break;
            }
            message = receiver.recv() => {
                let Some(message) = message else { break };
                dispatch_message(&app, &input, &waker, &pending_artwork, message);
            }
            _ = ticks.tick() => {
                dispatch_message(&app, &input, &waker, &pending_artwork, Message::Tick);
            }
        }
        // Here rather than in a frame: a minimised window draws none.
        let app = app.lock();
        crate::taskbar::sync(
            app.now.is_some(),
            app.transport == am_audio::Transport::Playing,
        );
    }
    // A change made right before closing has not seen a tick yet.
    {
        let mut app = app.lock();
        app.save_config_if_changed();
        app.save_session_state();
    }
}

#[derive(Clone)]
struct PlaylistDeletion {
    id: String,
    name: String,
    local: bool,
}

#[derive(Clone)]
struct TrackDeletion {
    track: am_core::Track,
}

struct GlassApp {
    app: SharedApp,
    input: UnboundedSender<Message>,
    waker: SharedWaker,
    pending_artwork: PendingArtwork,
    lyrics_view: lyrics::LyricsView,
    glow: glow::Glow,
    covers: artwork::ArtworkCache,
    /// Thumbnails already asked for, so a frame does not ask twice.
    artwork_requested: RefCell<HashSet<String>>,
    window: Option<WindowHandle>,
    window_maximized: bool,
    last_window_size: Option<(f32, f32)>,
    seeking: bool,
    nav_index: usize,
    library_tab: usize,
    text_editing: bool,
    /// Track whose artist and album ids were last asked for.
    links_requested: Option<String>,
    playlist_view: crate::playlist_view::PlaylistView,
    big_player: big_player::BigPlayer,
    card_motion: card_motion::CardMotion,
    /// Playlist page whose rows can be dragged into a new order, if any.
    /// Set while the page is drawn and cleared at the start of every frame.
    drag_reorder: Option<String>,
    /// The row being carried to another place of the list.
    track_drag: Option<crate::track_drag::TrackDrag>,
    /// The rows of the reorderable list laid out this frame, for the drag.
    drag_rows: Vec<(usize, Rect)>,
    /// Playlist waiting for the delete confirmation, if any.
    playlist_deletion: Option<PlaylistDeletion>,
    /// Track waiting for the library deletion confirmation, if any.
    track_deletion: Option<TrackDeletion>,
    /// The Properties window of a track, while it is open.
    properties: Option<properties::PropertiesWindow>,
}

impl GlassApp {
    fn send(&self, message: Message) {
        let _ = self.input.send(message);
    }

    /// Captures the native client size in logical points. This is the same
    /// unit used to create the window, so DPI changes do not create a second
    /// source of truth for the saved size.
    fn capture_window_size(&mut self, window: &rust_glass::winit::window::Window) {
        let logical = window.inner_size().to_logical::<f32>(window.scale_factor());
        let size = (logical.width, logical.height);
        if size.0.is_finite()
            && size.1.is_finite()
            && size.0 > 0.0
            && size.1 > 0.0
            && self.last_window_size != Some(size)
            // The size to come back to is the one before filling the monitor.
            && !self.big_player.fullscreen
        {
            self.last_window_size = Some(size);
            self.send(Message::WindowResized(size.0, size.1));
        }
    }

    fn cover(&self, artwork: &am_core::Artwork) -> Option<&artwork::Cover> {
        self.covers
            .get(&artwork_cache_key(&artwork.sized(ARTWORK_DETAIL_SIZE)))
            .or_else(|| {
                self.covers
                    .get(&artwork_cache_key(&artwork.sized(ARTWORK_THUMBNAIL_SIZE)))
            })
    }

    /// The image of something on screen. A missing one is asked for, as it may
    /// have been freed since it was first loaded.
    fn artwork(&self, artwork: Option<&am_core::Artwork>) -> Option<ImageId> {
        let artwork = artwork?;
        if let Some(cover) = self.cover(artwork) {
            return Some(cover.image);
        }
        let key = artwork_cache_key(&artwork.sized(ARTWORK_THUMBNAIL_SIZE));
        if self.artwork_requested.borrow_mut().insert(key) {
            self.send(Message::PrefetchArtworks(vec![artwork.clone()]));
        }
        None
    }

    /// The image of something drawn large: the thumbnail stands in until the
    /// full size has arrived.
    fn large_artwork(&self, artwork: Option<&am_core::Artwork>) -> Option<ImageId> {
        let artwork = artwork?;
        let url = artwork_cache_key(&artwork.sized(ARTWORK_DETAIL_SIZE));
        if let Some(cover) = self.covers.get(&url) {
            return Some(cover.image);
        }
        if self.artwork_requested.borrow_mut().insert(url) {
            self.send(Message::LoadArtwork(artwork.clone()));
        }
        self.covers
            .get(&artwork_cache_key(&artwork.sized(ARTWORK_THUMBNAIL_SIZE)))
            .map(|cover| cover.image)
    }

    /// `request_visible_artwork` for a card, which needs the full size.
    fn request_card_artwork(&mut self, visible: bool, artwork: Option<&am_core::Artwork>) {
        if visible {
            self.large_artwork(artwork);
        }
    }

    /// The image for a row of a list, which may be scrolled out of sight: it is
    /// kept and asked for only through `request_visible_artwork`.
    fn listed_artwork(&self, artwork: Option<&am_core::Artwork>) -> Option<ImageId> {
        let artwork = artwork?;
        self.covers
            .peek(&artwork_cache_key(&artwork.sized(ARTWORK_DETAIL_SIZE)))
            .or_else(|| {
                self.covers
                    .peek(&artwork_cache_key(&artwork.sized(ARTWORK_THUMBNAIL_SIZE)))
            })
            .map(|cover| cover.image)
    }

    fn upload_artwork(&mut self, ctx: &mut Context) {
        self.sweep_card_motion(ctx);
        let evicted = self.covers.next_frame(artwork::CAPACITY);
        if !evicted.is_empty() {
            let mut urls = Vec::with_capacity(evicted.len());
            for (url, cover) in evicted {
                ctx.remove_image(cover.image);
                if let Some(backdrop) = cover.backdrop {
                    ctx.remove_image(backdrop);
                }
                self.artwork_requested.get_mut().remove(&url);
                urls.push(url);
            }
            self.send(Message::ArtworksEvicted(urls));
        }
        let pending = std::mem::take(&mut *self.pending_artwork.lock());
        for artwork in pending {
            if self.covers.contains(&artwork.url) {
                continue;
            }
            let (width, height) = artwork.image.dimensions();
            // Four bytes a pixel, and a third more for the smaller versions.
            let bytes = width as usize * height as usize * 16 / 3;
            let id = ctx.add_image(width, height, artwork.image.into_raw());
            let (width, height) = artwork.backdrop.dimensions();
            let soft = ctx.add_image(width, height, artwork.backdrop.into_raw());
            let previous = self.covers.insert(artwork.url.clone(), id, Some(soft));
            if let Some(previous) = previous {
                ctx.remove_image(previous.image);
                if let Some(backdrop) = previous.backdrop {
                    ctx.remove_image(backdrop);
                }
            }
            self.covers.set_color(&artwork.url, artwork.color);
            self.covers.set_bytes(&artwork.url, bytes);
        }
    }

    /// Requests a thumbnail once, when its row actually enters the viewport.
    /// Large playlists therefore cost a handful of image requests, not thousands.
    fn request_visible_artwork(&mut self, visible: bool, artwork: Option<&am_core::Artwork>) {
        if visible {
            self.artwork(artwork);
        }
    }

    fn destination(index: usize) -> Screen {
        match index {
            0 => Screen::Home,
            1 => Screen::Browse,
            2 => Screen::Library,
            3 => Screen::Stations,
            4 => Screen::Queue,
            6 => Screen::Downloaded,
            _ => Screen::Search,
        }
    }

    fn sync_nav(&mut self, screen: &Screen) {
        let index = match screen {
            Screen::Home => Some(0),
            Screen::Browse => Some(1),
            Screen::Library => Some(2),
            Screen::Stations => Some(3),
            Screen::Queue => Some(4),
            Screen::Search => Some(5),
            Screen::Downloaded => Some(6),
            _ => None,
        };
        if let Some(index) = index {
            self.nav_index = index;
        }
    }

    fn draw_compact_tabs(&mut self, ctx: &mut Context, metrics: Metrics) {
        let mut selected = self.nav_index;
        let center = vec2(ctx.screen.center().x, metrics.tab_y + 33.0);
        if TabBar::new(&mut selected, &NAV_ITEMS).show_at(ctx, Id::new("liquid-tabs"), center) {
            self.nav_index = selected;
            self.send(Message::Navigate(Self::destination(selected)));
            ctx.request_relayout();
        }
    }

    fn draw_account_fab(&self, ctx: &mut Context, app: &App) {
        let width = ctx.screen.width();
        region(
            ctx,
            "account-lens",
            rect(width - 64.0, 20.0, 44.0, 44.0),
            |ui| {
                let response = ui.allocate_response(vec2(44.0, 44.0), Sense::Click);
                let surface = ui.glass(
                    response.id,
                    response.rect,
                    Corner::Capsule,
                    theme::regular(app.dark),
                    true,
                );
                ui.painter().icon(
                    response.rect.center(),
                    21.0,
                    Icon::User,
                    crate::song_tone::text(surface.text_color()),
                );
                ui.ctx.focusable(response.id);
                ui.ctx.access_label(response.id, "Account");
                ui.focus_ring(response.id, response.rect, Corner::Capsule);
                if response.clicked() {
                    self.send(Message::Navigate(Screen::Account));
                }
            },
        );
    }

    fn draw_art(&self, ui: &mut Ui, artwork: Option<&am_core::Artwork>, size: f32) {
        let area = ui.allocate(vec2(size, size));
        let image = self.artwork(artwork);
        widgets::cover(ui, area, image, rounded::SMALL_COVER, ui.ctx.theme.dark);
    }

    fn draw_page(&mut self, ui: &mut Ui, app: &App, metrics: Metrics) {
        match &app.screen {
            Screen::Home => self.draw_home(ui, app, metrics),
            Screen::Stations => self.draw_stations(ui, app, metrics),
            Screen::Browse => self.draw_browse(ui, app, metrics),
            Screen::Search => self.draw_search(ui, app, metrics),
            Screen::Library => self.draw_library(ui, app, metrics),
            Screen::Downloaded => self.draw_downloaded(ui, app),
            Screen::Artist(name) if app.artists.pages.contains_key(name) => {
                self.draw_artist(ui, app, metrics, name)
            }
            Screen::Artist(name) if app.artists.loading.as_ref() == Some(name) => {
                widgets::empty_state(ui, name, "Caricamento\u{2026}", app.dark)
            }
            Screen::Album(_) | Screen::Playlist(_) | Screen::Artist(_) => {
                self.draw_detail(ui, app, metrics)
            }
            Screen::Queue => self.draw_queue(ui, app),
            // A full-bleed page of its own, drawn by `draw_lyrics`.
            Screen::Lyrics => {}
            Screen::Settings => self.draw_settings(ui, app),
            Screen::Devices => self.draw_devices(ui, app),
            Screen::Diagnostics => self.draw_diagnostics(ui, app),
            Screen::Account => self.draw_account(ui, app),
            Screen::RecentlyAdded => self.draw_recently_added(ui, app),
            Screen::Favourites => self.draw_favourites(ui, app),
            Screen::History => self.draw_history(ui, app),
            Screen::Albums => self.draw_album_page(ui, app, metrics),
            Screen::Artists => self.draw_artists(ui, app),
            Screen::Songs => self.draw_songs(ui, app),
            Screen::Playlists => self.draw_my_playlists(ui, app, metrics),
            Screen::NewPlaylist => self.draw_new_playlist(ui, app),
            Screen::ImportTrack => self.draw_local_editor(ui, app),
            Screen::FullPlayer => self.draw_full_player(ui, app),
        }
        // Keep playlist progress visible while the listener moves to another
        // page. The downloaded and playlist pages draw it in their own layout.
        let local_playlist_progress = matches!(&app.screen, Screen::Downloaded)
            || matches!(&app.screen, Screen::Playlist(id) if app
                .playlist_download()
                .is_some_and(|state| &state.playlist == id));
        if !local_playlist_progress {
            downloads::draw_playlist_progress_global(ui, app);
        }
        downloads::draw_single_downloads_global(ui, app);
        if let Some(error) = app.error.as_deref() {
            ui.space(spacing::XL);
            ui.card(|ui| {
                ui.horizontal(|ui| {
                    let icon_position = ui.next_pos() + vec2(12.0, 12.0);
                    ui.painter()
                        .icon(icon_position, 22.0, Icon::Warning, colors::DANGER);
                    ui.allocate(vec2(26.0, 24.0));
                    ui.vertical((ui.available_width() - 110.0).max(100.0), |ui| {
                        ui.strong("Si è verificato un problema");
                        ui.secondary(error);
                    });
                    if ui.button("Chiudi").clicked() {
                        self.send(Message::DismissStatus);
                    }
                });
            });
        } else if let Some(status) = app.status.as_deref() {
            ui.space(spacing::LG);
            ui.secondary(status);
        }
    }

    fn draw_home(&mut self, ui: &mut Ui, app: &App, metrics: Metrics) {
        widgets::page_title(ui, "Home", None, app.dark);
        let apple_shelves = self.draw_shelves(ui, app, metrics);
        // This shelf is local and must remain visible with or without Apple
        // content; returning early for Apple shelves would hide it.
        self.draw_station_shelf(ui, app, metrics);
        if apple_shelves || !app.stations().is_empty() {
            return;
        }
        if app.home.loading {
            ui.secondary("Carico la tua Home…");
            return;
        }
        widgets::empty_state(
            ui,
            "La tua Home è vuota",
            "Collega Apple Music per vedere playlist consigliate e classifiche.",
            app.dark,
        );
        ui.space(spacing::MD);
        if ui
            .add(Button::new("Collega Apple Music").icon(Icon::User))
            .clicked()
        {
            self.send(Message::Navigate(Screen::Account));
        }
        if !app.library.albums.is_empty() {
            ui.space(spacing::XXL);
            widgets::section_title(ui, "Aggiunti di recente", app.dark);
            self.draw_albums(ui, &app.library.albums, 10, metrics);
        }
    }

    fn draw_browse(&mut self, ui: &mut Ui, app: &App, metrics: Metrics) {
        widgets::page_title(ui, "Esplora", None, app.dark);
        if self.draw_browse_blocks(ui, app, metrics) {
            return;
        }
        if app.home.browse_loading {
            ui.secondary("Carico Esplora…");
            return;
        }
        widgets::empty_state(
            ui,
            "Esplora non è disponibile",
            "Collega Apple Music per vedere novità e classifiche.",
            app.dark,
        );
        ui.space(spacing::XXL);
        widgets::section_title(ui, "Sfoglia per genere", app.dark);
        self.draw_genres(ui, metrics, usize::MAX);
    }

    fn draw_library(&mut self, ui: &mut Ui, app: &App, metrics: Metrics) {
        widgets::page_title(
            ui,
            "Libreria",
            Some(&format!(
                "{} brani · {} album · {} artisti",
                app.library.tracks.len(),
                app.library.albums.len(),
                app.library.artists.len()
            )),
            app.dark,
        );
        ui.horizontal(|ui| {
            ui.segmented(&mut self.library_tab, &["Album", "Brani", "Playlist"]);
            if widgets::plain_icon(ui, Icon::Download).clicked() {
                self.send(Message::RefreshLibrary);
            }
        });
        ui.space(spacing::XL);
        match self.library_tab {
            0 => self.draw_albums(ui, &app.library.albums, usize::MAX, metrics),
            1 => self.draw_tracks(ui, &app.library.tracks, usize::MAX, app),
            _ => self.draw_playlists(ui, &app.playlists, usize::MAX, metrics),
        }
        if (self.library_tab == 0 && app.library.albums.is_empty())
            || (self.library_tab == 1 && app.library.tracks.is_empty())
            || (self.library_tab == 2 && app.playlists.is_empty())
        {
            widgets::empty_state(
                ui,
                "Qui c’è spazio per la tua musica",
                "Aggiungi una cartella locale dalle impostazioni o collega Apple Music.",
                app.dark,
            );
        }
    }

    fn draw_queue(&mut self, ui: &mut Ui, app: &App) {
        widgets::page_title(
            ui,
            "In coda",
            Some("La prossima musica, senza interrompere l’ascolto."),
            app.dark,
        );
        if app.queue.is_empty() {
            widgets::empty_state(
                ui,
                "La coda è vuota",
                "Apri un album e premi Play oppure aggiungilo con il pulsante +.",
                app.dark,
            );
            ui.space(spacing::MD);
            if ui
                .add(Button::new("Scopri musica").icon(Icon::Grid))
                .clicked()
            {
                self.send(Message::Navigate(Screen::Browse));
            }
        } else {
            if widgets::solid_button(ui, "Riproduci la coda", Icon::Play, 230.0).clicked() {
                self.send(Message::PlayTracks {
                    tracks: app.queue.clone(),
                    start: app.queue_index,
                });
            }
            ui.space(spacing::XL);
            self.draw_tracks(ui, &app.queue, usize::MAX, app);
        }
    }

    fn draw_settings(&mut self, ui: &mut Ui, app: &App) {
        let config = app.services.config.lock().clone();
        widgets::page_title(
            ui,
            "Impostazioni",
            Some("Le modifiche vengono applicate e salvate subito."),
            app.dark,
        );

        section(ui, "Aspetto e riproduzione", |ui| {
            let mut dark = app.dark;
            if ui.toggle(&mut dark, "Aspetto scuro").changed() {
                self.send(Message::ToggleTheme);
            }
            ui.strong("Player grande");
            ui.horizontal(|ui| {
                use am_config::PlayerStyle;
                for (style, label) in [
                    (PlayerStyle::Classic, "Classico"),
                    (PlayerStyle::Immersive, "Immersivo"),
                ] {
                    let chosen = config.ui.player_style == style;
                    if ui.add(Button::new(label).selected(chosen)).clicked() {
                        self.send(Message::SetPlayerStyle(style));
                    }
                }
            });
            ui.secondary("Si apre dalla copertina nella barra di riproduzione.");
            let mut shuffle = app.shuffle;
            if ui.toggle(&mut shuffle, "Riproduzione casuale").changed() {
                self.send(Message::ToggleShuffle);
            }
            let mut automix = app.automix;
            if ui.toggle(&mut automix, "Automix").changed() {
                self.send(Message::ToggleAutomix);
            }
            let mut exclusive = app.exclusive;
            if ui
                .toggle(&mut exclusive, "Uscita audio esclusiva")
                .changed()
            {
                self.send(Message::ToggleExclusive);
            }
            let mut debug = app.debug;
            if ui.toggle(&mut debug, "Pannello diagnostico").changed() {
                self.send(Message::ToggleDebug);
            }
            let mut slow_network = config.apple_music.cache_track_in_ram;
            if ui
                .toggle(&mut slow_network, "Modalità connessione lenta")
                .changed()
            {
                self.send(Message::ToggleSlowNetwork);
            }
            ui.secondary("La cache in RAM evita di riscaricare i segmenti durante il seek.");
        });
        ui.space(spacing::LG);

        section(ui, "Audio", |ui| {
            ui.strong("Volume");
            let mut volume = app.volume;
            if ui.slider(&mut volume, 0.0..=1.0).changed() {
                self.send(Message::SetVolume(volume));
            }
            ui.secondary(&format!(
                "Buffer audio: {} frame",
                config.audio.buffer_frames
            ));
            ui.strong("Passo del volume");
            let mut volume_step = config.audio.volume_step;
            if ui.slider(&mut volume_step, 0.01..=0.5).changed() {
                self.send(Message::SetVolumeStep(volume_step));
            }
            ui.secondary("Si applica allo scroll sul volume e ai tasti + / -.");
            if app.exclusive && app.volume < 1.0 {
                ui.secondary("Per il bit-perfect, imposta il volume al 100%.");
            }
            ui.horizontal(|ui| {
                if ui
                    .add(Button::new("Uscite audio").icon(Icon::Volume))
                    .clicked()
                {
                    self.send(Message::Navigate(Screen::Devices));
                }
                if ui
                    .add(Button::new("Diagnostica").icon(Icon::Info))
                    .clicked()
                {
                    self.send(Message::ToggleDiagnostics);
                }
            });
        });
        ui.space(spacing::LG);

        section(ui, "Profilo Automix", |ui| {
            ui.secondary(am_automix::profile_label(app.profile));
            ui.horizontal(|ui| {
                for profile in am_automix::all_profiles() {
                    let label = format!("{profile:?}");
                    if ui
                        .add(Button::new(&label).selected(profile == app.profile))
                        .clicked()
                    {
                        self.send(Message::SetProfile(profile));
                    }
                }
            });
        });
        ui.space(spacing::LG);

        section(ui, "Libreria locale", |ui| {
            ui.secondary(&format!(
                "Estensioni: {}",
                config.library.extensions.join(", ")
            ));
            let mut folder = app.folder_input.clone();
            let response = ui.text_edit(&mut folder, "Percorso della cartella musicale");
            self.text_editing |= response.focused;
            if response.changed() {
                self.send(Message::FolderChanged(folder));
            }
            ui.horizontal(|ui| {
                if ui
                    .add(Button::new("Importa cartella").icon(Icon::Folder))
                    .clicked()
                {
                    self.send(Message::ImportFolder);
                }
                if ui.button("Scansiona").clicked() {
                    self.send(Message::ScanLibrary);
                }
                if ui.button("Aggiorna").clicked() {
                    self.send(Message::RefreshLibrary);
                }
            });
            for folder in &app.library.local_folders {
                ui.secondary(folder);
            }
        });
        ui.space(spacing::LG);
        ui.horizontal(|ui| {
            if ui.button("Aggiorna dispositivi").clicked() {
                self.send(Message::LoadDevices);
            }
            if ui.button("Account").clicked() {
                self.send(Message::Navigate(Screen::Account));
            }
        });
        ui.space(spacing::SM);
        ui.secondary(&format!("Ripetizione: {}", app.repeat.label()));
        if ui.button("Cambia ripetizione").clicked() {
            self.send(Message::CycleRepeat);
        }
    }

    fn draw_devices(&mut self, ui: &mut Ui, app: &App) {
        widgets::page_title(
            ui,
            "Uscita audio",
            Some("Scegli il dispositivo che riproduce la musica."),
            app.dark,
        );
        if ui
            .add(Button::new("Aggiorna").icon(Icon::Download))
            .clicked()
        {
            self.send(Message::LoadDevices);
        }
        ui.space(spacing::LG);
        if app.devices.is_empty() {
            widgets::empty_state(
                ui,
                "Ricerca dei dispositivi",
                "Le uscite audio disponibili appariranno qui.",
                app.dark,
            );
        }
        for device in &app.devices {
            ui.card(|ui| {
                ui.horizontal(|ui| {
                    ui.vertical((ui.available_width() - 140.0).max(120.0), |ui| {
                        ui.strong(&device.name);
                        ui.secondary(&format!("{} canali", device.max_channels));
                    });
                    if ui.button("Seleziona").clicked() {
                        self.send(Message::SelectDevice(device.key.clone()));
                    }
                });
            });
            ui.space(spacing::SM);
        }
    }

    fn draw_diagnostics(&mut self, ui: &mut Ui, app: &App) {
        widgets::page_title(
            ui,
            "Diagnostica audio",
            Some("Dettagli aggiornati dal motore di riproduzione."),
            app.dark,
        );
        ui.card(|ui| {
            ui.strong("Percorso audio");
            ui.label(&format!("{:#?}", app.path));
            if let Some(stats) = &app.stats {
                ui.separator();
                ui.strong("Statistiche in tempo reale");
                ui.label(&format!("{stats:#?}"));
            }
            if let Some((done, total)) = app.progress {
                ui.separator();
                ui.strong("Trasferimento");
                ui.label(&match total {
                    Some(total) if total > 0 => format!("{done} / {total} byte"),
                    _ => format!("{done} byte"),
                });
            }
        });
        ui.space(spacing::MD);
        if ui
            .add(Button::new("Impostazioni audio").icon(Icon::Sliders))
            .clicked()
        {
            self.send(Message::Navigate(Screen::Settings));
        }
    }

    fn draw_account(&mut self, ui: &mut Ui, app: &App) {
        widgets::page_title(ui, "Account", None, app.dark);
        if app.connected() {
            widgets::empty_state(
                ui,
                "Apple Music è collegato",
                app.account_note
                    .as_deref()
                    .unwrap_or("Il catalogo e la riproduzione sono disponibili."),
                app.dark,
            );
            ui.space(spacing::MD);
            ui.horizontal(|ui| {
                if ui.button("Ricollega").clicked() {
                    self.send(Message::ConnectAccount);
                }
                if ui.add(Button::new("Esci").tinted(colors::DANGER)).clicked() {
                    self.send(Message::DisconnectAccount);
                }
            });
        } else {
            ui.label("Accedi per cercare e ascoltare il catalogo Apple Music.");
            ui.space(spacing::LG);
            ui.card(|ui| {
                let mut email = app.login_email.clone();
                let response = ui.text_edit(&mut email, "Email Apple ID");
                self.text_editing |= response.focused;
                if response.changed() {
                    self.send(Message::LoginEmailChanged(email));
                }
                let mut password = app.login_password.clone();
                let response = ui.add(TextEdit::new(&mut password).hint("Password").password());
                self.text_editing |= response.focused;
                if response.changed() {
                    self.send(Message::LoginPasswordChanged(password));
                }
                if app.pending_2fa.is_some() {
                    let mut code = app.login_code.clone();
                    let response = ui.text_edit(&mut code, "Codice di verifica");
                    self.text_editing |= response.focused;
                    if response.changed() {
                        self.send(Message::LoginCodeChanged(code));
                    }
                    if widgets::solid_button(ui, "Verifica codice", Icon::Check, 230.0).clicked() {
                        self.send(Message::LoginCodeSubmit);
                    }
                } else if widgets::solid_button(ui, "Accedi", Icon::User, 230.0).clicked() {
                    self.send(Message::LoginSubmit);
                }
                if app.account_busy {
                    ui.spinner();
                }
                if let Some(note) = app.account_note.as_deref() {
                    ui.secondary(note);
                }
            });
        }
    }

    fn draw_full_player(&mut self, ui: &mut Ui, app: &App) {
        if ui
            .add(Button::icon_only(Icon::ChevronLeft).clear())
            .clicked()
        {
            self.send(Message::Back);
        }
        ui.space(spacing::LG);
        if let Some(track) = app.now.as_ref() {
            ui.align = Align::Center;
            let size = ui.available_width().min(330.0);
            self.draw_art(ui, track.artwork.as_ref(), size);
            ui.space(spacing::XL);
            ui.styled_text(
                &track.title,
                TextStyle::new(typography::TITLE_ALBUM)
                    .weight(Weight::Bold)
                    .wrap(ui.available_width())
                    .align(rust_glass::text::TextAlign::Center),
                colors::label(app.dark),
            );
            let width = ui.available_width().min(560.0);
            let row = ui.allocate(vec2(width, 22.0));
            self.credits_line(ui, app, "full-credits", row, typography::SUBTITLE, true);
            if let Some(tier) = track.tier().badge() {
                ui.caption(tier);
            }
            ui.space(spacing::XL);
            let duration = app.duration_ms().unwrap_or(1).max(1) as f32;
            let mut position = app.position_ms() as f32;
            let scrubber = ui.add(
                Slider::new(&mut position, 0.0..=duration)
                    .width(ui.available_width().min(560.0))
                    .tint(crate::song_tone::accent(colors::SYSTEM_BLUE)),
            );
            if scrubber.changed() {
                self.seeking = true;
                self.send(Message::ScrubberMoved(position));
            } else if self.seeking && !scrubber.held {
                self.seeking = false;
                self.send(Message::SeekReleased);
            }
            ui.horizontal_centered(|ui| {
                self.shuffle_button(ui, app);
                if widgets::plain_icon(ui, Icon::Backward).clicked() {
                    self.send(Message::Previous);
                }
                let playing = app.transport == am_audio::Transport::Playing;
                if widgets::solid_button(
                    ui,
                    if playing { "Pausa" } else { "Play" },
                    if playing { Icon::Pause } else { Icon::Play },
                    190.0,
                )
                .clicked()
                {
                    self.send(Message::TogglePlay);
                }
                if widgets::plain_icon(ui, Icon::Forward).clicked() {
                    self.send(Message::Next);
                }
                self.repeat_button(ui, app);
            });
            ui.space(spacing::LG);
            let show_lyrics = ui.add_enabled(app.lyrics_available(), |ui| {
                ui.add(Button::new("Mostra testo").icon(Icon::Music))
                    .clicked()
            });
            if show_lyrics {
                self.send(Message::Navigate(Screen::Lyrics));
                self.send(Message::LoadLyrics(track.id.0.clone()));
            }
        } else {
            widgets::empty_state(
                ui,
                "Nessun brano in riproduzione",
                "Scegli un brano dalla libreria o dalla ricerca.",
                app.dark,
            );
        }
    }

    fn draw_genres(&mut self, ui: &mut Ui, metrics: Metrics, limit: usize) {
        let columns = metrics.genre_columns();
        for chunk in GENRES
            .iter()
            .take(limit)
            .collect::<Vec<_>>()
            .chunks(columns)
        {
            ui.grid(columns, spacing::MD, |ui, column| {
                if let Some(genre) = chunk.get(column) {
                    if widgets::genre_tile(ui, genre.label, genre.color, genre.icon).clicked() {
                        self.send(Message::SearchChanged(genre.query.into()));
                        self.send(Message::SearchSubmitted);
                    }
                }
            });
            ui.space(spacing::MD);
        }
    }

    fn draw_albums(
        &mut self,
        ui: &mut Ui,
        albums: &[am_core::Album],
        limit: usize,
        metrics: Metrics,
    ) {
        let columns = metrics.album_columns();
        for chunk in albums
            .iter()
            .take(limit)
            .collect::<Vec<_>>()
            .chunks(columns)
        {
            ui.grid(columns, spacing::XL, |ui, column| {
                if let Some(album) = chunk.get(column) {
                    let image = self.listed_artwork(album.artwork.as_ref());
                    let response =
                        widgets::album_card(ui, &album.title, &album.artist, image, app_dark(ui));
                    self.request_card_artwork(
                        response.rect.intersects(&ui.clip),
                        album.artwork.as_ref(),
                    );
                    if response.clicked() {
                        self.send(Message::OpenAlbum(album.id.0.clone()));
                    }
                }
            });
            ui.space(spacing::XL);
        }
    }

    fn draw_playlists(
        &mut self,
        ui: &mut Ui,
        playlists: &[am_core::Playlist],
        limit: usize,
        metrics: Metrics,
    ) {
        let columns = metrics.album_columns();
        for chunk in playlists
            .iter()
            .take(limit)
            .collect::<Vec<_>>()
            .chunks(columns)
        {
            ui.grid(columns, spacing::XL, |ui, column| {
                if let Some(playlist) = chunk.get(column) {
                    let image = self.listed_artwork(playlist.artwork.as_ref());
                    let subtitle = playlist.description.as_deref().unwrap_or("Playlist");
                    let response = widgets::album_card(
                        ui,
                        &playlist.name,
                        &widgets::fitted(subtitle, 120.0, 14.0),
                        image,
                        app_dark(ui),
                    );
                    self.request_card_artwork(
                        response.rect.intersects(&ui.clip),
                        playlist.artwork.as_ref(),
                    );
                    if response.clicked() {
                        self.send(Message::OpenPlaylist(playlist.id.0.clone()));
                    }
                }
            });
            ui.space(spacing::XL);
        }
    }

    fn track_audio(&mut self, app: &App, track: &am_core::Track) -> Option<am_core::AudioBadge> {
        if am_catalog::is_local(&track.id.0) && !app.local_quality_known(&track.id.0) {
            self.send(Message::ProbeLocalQuality(track.id.0.clone()));
        }
        app.audio_badge(track)
    }

    fn draw_tracks(&mut self, ui: &mut Ui, tracks: &[am_core::Track], limit: usize, app: &App) {
        let count = tracks.len().min(limit);
        let reorderable = self.drag_reorder.is_some();
        if reorderable {
            self.drag_rows.clear();
            // A drag that lost its page or its rows ends without a move.
            let alive = self.track_drag.as_ref().is_some_and(|drag| {
                self.drag_reorder.as_deref() == Some(drag.playlist.as_str()) && drag.from < count
            });
            if !alive {
                self.track_drag = None;
            }
        } else {
            // No page here can reorder: a drag in flight ends without a move.
            self.track_drag = None;
        }
        // Rows touch each other: only the hairline separates them.
        let spacing = std::mem::replace(&mut ui.spacing, 0.0);
        for (index, track) in tracks.iter().take(count).enumerate() {
            let divider = index + 1 < count;
            // A row far from the screen only takes its space. The margin keeps
            // the next rows reachable with the keyboard.
            let row = Rect::from_min_size(
                ui.next_pos(),
                vec2(ui.available_width(), widgets::TRACK_ROW),
            );
            if reorderable {
                // Even a row out of sight says where the list goes on, so a
                // carried row can land before or after it.
                self.drag_rows.push((index, row));
            }
            if !row.expand(192.0).intersects(&ui.clip) && !ui.ctx.accessibility() {
                let response = ui.allocate_response(row.size(), Sense::Hover);
                if ui.ctx.popup_open(response.id.with("ctx")) {
                    self.track_menu(ui, &response, track, app);
                }
                if divider {
                    widgets::track_divider(ui);
                }
                continue;
            }
            let active = app
                .now
                .as_ref()
                .is_some_and(|current| current.id == track.id);
            let image = self.listed_artwork(track.artwork.as_ref());
            let duration = am_platform::format_duration(track.duration_ms);
            let audio = self.track_audio(app, track);
            let row = widgets::TrackRow {
                title: &track.title,
                artist: &track.artist,
                album: &track.album,
                duration: &duration,
                info: &track.info,
                audio,
                upload: app.upload_badge(&track.id.0),
                downloaded: app.is_downloaded(&track.id.0),
                playing: active && app.transport == am_audio::Transport::Playing,
            };
            // The row stays in its place, faded, while its copy is carried.
            let carried = self
                .track_drag
                .as_ref()
                .is_some_and(|drag| drag.from == index);
            let opacity = ui.opacity;
            if carried {
                ui.opacity = opacity * 0.3;
            }
            let (response, artist_clicked) = widgets::track_row(ui, &row, image, active, app.dark);
            if carried {
                ui.opacity = opacity;
            }
            if artist_clicked {
                self.send(Message::OpenTrackArtist {
                    id: track.id.0.clone(),
                    name: track.artist.clone(),
                });
            }
            self.request_visible_artwork(
                response.rect.intersects(&ui.clip),
                track.artwork.as_ref(),
            );
            if reorderable && self.track_drag.is_none() {
                if response.hovered {
                    ui.ctx.cursor = rust_glass::context::Cursor::Grab;
                }
                // A press that moves picks the row up; a click never does.
                let moved = response.pointer.is_some_and(|at| {
                    (at - ui.ctx.input.press_origin).length() > crate::track_drag::SLOP
                });
                if response.held && ui.ctx.dragged_id().is_none() && moved {
                    self.track_drag = Some(crate::track_drag::TrackDrag {
                        playlist: self.drag_reorder.clone().unwrap_or_default(),
                        from: index,
                        grab: ui.ctx.input.press_origin.y - response.rect.min.y,
                        zone: 0.0,
                        target: index,
                    });
                }
            }
            // A click that became a drag plays nothing.
            if self.track_drag.is_none() && response.clicked() {
                let (tracks, start) = self
                    .playlist_view
                    .queue_from(track, index)
                    .unwrap_or_else(|| (tracks.iter().take(count).cloned().collect(), index));
                self.send(Message::PlayTracks { tracks, start });
            }
            if response.rect.intersects(&ui.clip) || ui.ctx.popup_open(response.id.with("ctx")) {
                self.track_menu(ui, &response, track, app);
            }
            if divider {
                widgets::track_divider(ui);
            }
        }
        ui.spacing = spacing;
        if reorderable {
            self.finish_track_drag(ui, tracks, count, app);
        }
    }

    /// Scrolls the page by itself while a row is carried to one of its edges,
    /// so a song travels inside a long playlist without the wheel. It runs
    /// before the page is laid out, with the same `ui` the area reads.
    fn scroll_for_drag(&mut self, ui: &mut Ui, app: &App, height: f32, metrics: Metrics) {
        // The drag lives only on the page it was picked up on. The page is
        // checked here, before it is drawn again, from what is open now.
        let open = self.track_drag.as_ref().is_some_and(|drag| {
            matches!(&app.screen, Screen::Playlist(id) if *id == drag.playlist)
                && (local_playlist_row(&drag.playlist).is_some()
                    || app
                        .detail_playlist
                        .as_ref()
                        .is_some_and(|p| p.id.0 == drag.playlist && p.editable))
        });
        if self.track_drag.is_some() && !open {
            self.track_drag = None;
            return;
        }
        let Some(drag) = &mut self.track_drag else {
            return;
        };
        let Some(pointer) = ui.ctx.input.pointer else {
            return;
        };
        // The page itself: under the title bar, over the player bar.
        let view = rect(
            metrics.content_x,
            TITLE_BAR,
            metrics.content_width,
            height - TITLE_BAR,
        )
        .shrink2(vec2(0.0, metrics.bottom_inset));
        let delta = drag.auto_scroll(view, pointer.y, ui.ctx.dt);
        if delta == 0.0 {
            return;
        }
        let at = scroll_offset(ui, "apple-music-page");
        set_scroll_offset(ui, "apple-music-page", vec2(at.x, (at.y + delta).max(0.0)));
        ui.ctx.request_repaint();
    }

    /// Where the carried row would land, the line that shows it, the drop
    /// and the copy under the pointer. Runs once the rows are laid out.
    fn finish_track_drag(
        &mut self,
        ui: &mut Ui,
        tracks: &[am_core::Track],
        count: usize,
        app: &App,
    ) {
        let Some(pointer) = ui.ctx.input.pointer else {
            self.track_drag = None;
            return;
        };
        let Some(drag) = self.track_drag.clone() else {
            return;
        };
        let land = crate::track_drag::insertion(&self.drag_rows, drag.from, pointer, count);
        let target = land.unwrap_or(drag.from);
        if let Some(carried) = self.track_drag.as_mut() {
            carried.target = target;
        }
        if ui.ctx.input.released {
            self.track_drag = None;
            if let Some(to) = land.filter(|to| *to != drag.from) {
                self.send(Message::PlaylistEdit(
                    crate::playlist_edit::PlaylistEdit::Reorder {
                        playlist: drag.playlist,
                        from: drag.from,
                        to,
                    },
                ));
            }
            return;
        }
        if let Some(track) = tracks.get(drag.from) {
            self.draw_lifted_track(ui, app, track, &drag, pointer);
        }
        if let Some(y) = crate::track_drag::line_y(&self.drag_rows, drag.from, target) {
            let accent = crate::song_tone::accent(colors::SYSTEM_BLUE);
            let (x, width) = self.drag_rows.first().map_or_else(
                || (ui.max_rect.min.x, ui.available_width()),
                |(_, row)| (row.min.x, row.width()),
            );
            // On its own layer above the copy: the line stays visible even
            // where the plate of glass covers the rows.
            let layer = ui.ctx.layer(Id::new("carried line"), Order::Tooltip);
            let mut painter = ui.ctx.painter(layer, ui.clip);
            painter.fill(rect(x, y - 1.5, width, 3.0), Corner::Radius(1.5), accent);
            painter.fill(rect(x + 2.0, y - 5.0, 8.0, 8.0), Corner::Capsule, accent);
        }
    }

    /// The carried row on a plate of glass under the pointer. It is drawn on
    /// the tooltip layer, above every row: its widgets take the pointer first,
    /// so the rows under it stay still, and its response is dropped.
    fn draw_lifted_track(
        &mut self,
        ui: &mut Ui,
        app: &App,
        track: &am_core::Track,
        drag: &crate::track_drag::TrackDrag,
        pointer: Vec2,
    ) {
        let Some((x, width)) = self
            .drag_rows
            .iter()
            .find(|(index, _)| *index == drag.from)
            .or_else(|| self.drag_rows.first())
            .map(|(_, row)| (row.min.x, row.width()))
        else {
            return;
        };
        let at = Rect::from_min_size(
            vec2(x, pointer.y - drag.grab),
            vec2(width, widgets::TRACK_ROW),
        );
        let id = Id::new("carried track");
        let layer = ui.ctx.layer(id, Order::Tooltip);
        let mut material = ui.ctx.theme.regular;
        material.shadow *= 1.6;
        let mut glass = Glass::new(at.expand(8.0), Corner::Radius(12.0), material).presence(1.0);
        let surface = ui
            .ctx
            .prepare_glass(id.with("plate"), &mut glass, true)
            .surface();
        ui.painter().glass(&glass);
        let duration = am_platform::format_duration(track.duration_ms);
        let audio = self.track_audio(app, track);
        let view = widgets::TrackRow {
            title: &track.title,
            artist: &track.artist,
            album: &track.album,
            duration: &duration,
            info: &track.info,
            audio,
            upload: app.upload_badge(&track.id.0),
            downloaded: app.is_downloaded(&track.id.0),
            playing: false,
        };
        let image = self.listed_artwork(track.artwork.as_ref());
        let dark = app.dark;
        // The copy sits on the tooltip layer above the page: drawn last, it
        // takes the pointer before the rows under it, which then stay still.
        // Its response is dropped: the row moves only when the pointer is let
        // go, and while it is held the rows ignore clicks anyway.
        let mut lifted = Ui::new(&mut *ui.ctx, layer, id.with("copy"), at);
        lifted.clip = ui.clip;
        lifted.spacing = 0.0;
        lifted.surface = surface;
        let _ = widgets::track_row(&mut lifted, &view, image, false, dark);
    }

    /// Draws the confirmation before a playlist delete edit is sent.
    /// Returns true while the modal is open, so global shortcuts stay inactive.
    fn draw_playlist_deletion_confirmation(&mut self, ctx: &mut Context) -> bool {
        let Some(confirmation) = self.playlist_deletion.clone() else {
            return false;
        };
        let mut open = true;
        let choice = alert(
            ctx,
            Id::new(("playlist-delete-confirmation", confirmation.id.clone())),
            &mut open,
            "Eliminare playlist?",
            &format!(
                "Eliminare la playlist «{}»? L’operazione non può essere annullata.",
                confirmation.name
            ),
            &["Annulla", "Elimina"],
        );
        if choice.is_some() || !open {
            self.playlist_deletion = None;
        }
        if choice == Some(1) {
            let edit = if confirmation.local {
                crate::playlist_edit::PlaylistEdit::DeleteLocalPlaylist {
                    playlist: confirmation.id,
                }
            } else {
                crate::playlist_edit::PlaylistEdit::DeletePlaylist {
                    playlist: confirmation.id,
                }
            };
            self.send(Message::PlaylistEdit(edit));
        }
        choice.is_none() && open
    }

    /// Draws the confirmation before a track is removed from the library.
    /// Returns true while the modal is open, so global shortcuts stay inactive.
    fn draw_track_deletion_confirmation(&mut self, ctx: &mut Context) -> bool {
        let Some(confirmation) = self.track_deletion.clone() else {
            return false;
        };
        let mut open = true;
        let choice = alert(
            ctx,
            Id::new(("track-delete-confirmation", confirmation.track.id.0.clone())),
            &mut open,
            "Eliminare brano?",
            &format!(
                "Eliminare «{}» dalla libreria? L’operazione non può essere annullata. Il file audio locale non viene cancellato.",
                confirmation.track.title
            ),
            &["Annulla", "Elimina"],
        );
        if choice.is_some() || !open {
            self.track_deletion = None;
        }
        if choice == Some(1) {
            self.playlist_deletion = None;
            self.send(Message::RemoveTrackFromLibrary(Box::new(
                confirmation.track,
            )));
        }
        choice.is_none() && open
    }

    fn handle_keyboard(&self, ctx: &mut Context) {
        if self.text_editing || ctx.input.preedit.is_some() {
            return;
        }
        let shortcuts = [
            (rust_glass::input::Key::Space, "space"),
            (rust_glass::input::Key::Escape, "escape"),
            (rust_glass::input::Key::Left, "left"),
            (rust_glass::input::Key::Right, "right"),
            (rust_glass::input::Key::Char('n'), "n"),
            (rust_glass::input::Key::Char('p'), "p"),
            (rust_glass::input::Key::Char('+'), "+"),
            (rust_glass::input::Key::Char('-'), "-"),
        ];
        for (key, name) in shortcuts {
            if ctx.input.take_key(key) {
                self.send(Message::KeysPressed(vec![name.to_string()]));
            }
        }
    }
}

fn app_dark(ui: &Ui) -> bool {
    ui.ctx.theme.dark
}

impl AppTrait for GlassApp {
    fn window_created(&mut self, window: &rust_glass::winit::window::Window) {
        tracing::info!("native window created");
        self.window = WindowHandle::of(window);
        self.window_maximized = window.is_maximized();
        if let Some(handle) = self.window {
            handle.install(window);
        }
        self.capture_window_size(window);
        let input = self.input.clone();
        crate::taskbar::install(window, move |button| {
            let _ = input.send(match button {
                crate::taskbar::Button::Previous => Message::Previous,
                crate::taskbar::Button::TogglePlay => Message::TogglePlay,
                crate::taskbar::Button::Next => Message::Next,
            });
        });
    }

    fn window_resized(&mut self, window: &rust_glass::winit::window::Window) {
        self.window_maximized = window.is_maximized();
        self.capture_window_size(window);
    }

    fn window_visibility_changed(&mut self, ctx: &mut Context, visible: bool) {
        if !visible {
            self.stop_motion(ctx);
            self.card_motion.stop_all(ctx);
        }
    }

    fn file_dropped(&mut self, _ctx: &mut Context, path: &std::path::Path) {
        let dropped = crate::local_editor::EditorMessage::Dropped(path.to_path_buf());
        self.send(Message::Editor(dropped));
    }

    fn close_requested(&mut self, ctx: &mut Context) -> bool {
        tracing::info!("native window close requested");
        let mut app = self.app.lock();
        let size = self
            .last_window_size
            .unwrap_or((ctx.screen.width(), ctx.screen.height()));
        if size.0.is_finite() && size.1.is_finite() && size.0 > 0.0 && size.1 > 0.0 {
            app.window_size = Some(size);
        }
        app.save_config_if_changed();
        app.save_session_state();
        true
    }

    fn setup(&mut self, ctx: &mut Context) {
        tracing::info!("glass app setup");
        *self.waker.lock() = ctx.waker();
        crate::fonts::install(&mut ctx.text);
        ctx.theme.accent = colors::SYSTEM_BLUE;
        ctx.theme.title_size = typography::TITLE_LARGE;
        ctx.theme.body_size = typography::BODY;
        ctx.theme.caption_size = typography::META;
        ctx.theme.control_height = 44.0;
        ctx.theme.spacing = spacing::MD;
        ctx.theme.glass_tint = 0.35;
    }

    fn update(&mut self, ctx: &mut Context, _: &FrameInfo) {
        let notifications = self.app.lock().take_notifications();
        for (icon, text) in notifications {
            ctx.toast(icon, text);
        }
        self.upload_artwork(ctx);
        self.text_editing = false;
        // Only the page being drawn can have its rows reordered.
        self.drag_reorder = None;
        let shared = self.app.clone();
        let app = shared.lock();
        self.sync_nav(&app.screen);
        let width = ctx.screen.width();
        let height = ctx.screen.height();
        let window_size = (width, height);
        if self.last_window_size != Some(window_size) && !self.big_player.fullscreen {
            self.last_window_size = Some(window_size);
            self.send(Message::WindowResized(width, height));
        }
        let metrics = Metrics::new(width, height);
        ctx.theme.dark = app.dark;
        self.draw_glow(ctx, &app);
        ctx.theme.accent = crate::song_tone::fill(colors::SYSTEM_BLUE);
        ctx.theme.title_size = typography::TITLE_LARGE;
        ctx.theme.body_size = typography::BODY;
        ctx.theme.caption_size = typography::META;
        ctx.theme.control_height = 44.0;
        ctx.theme.spacing = spacing::MD;
        ctx.theme.regular = theme::regular(app.dark);
        ctx.theme.thick = theme::raised(app.dark);
        ctx.theme.clear = theme::control();
        ctx.theme.lens = theme::lens();
        ctx.theme.blob = Material {
            tint: Some(colors::GLASS_LENS),
            ..Material::BLOB
        };
        ctx.clear_color = colors::canvas(app.dark);

        let full_player = matches!(app.screen, Screen::FullPlayer);
        // Nothing of the page shows below the immersive player.
        let covered = self.big_player.covers && !full_player;
        if covered {
        } else if matches!(app.screen, Screen::Lyrics) {
            self.draw_lyrics(ctx, &app, metrics);
        } else {
            region(
                ctx,
                "page-content",
                rect(
                    metrics.content_x,
                    TITLE_BAR,
                    metrics.content_width,
                    height - TITLE_BAR,
                ),
                |ui| {
                    // While a row is carried to an edge, the page scrolls by
                    // itself: it moves the page this frame is drawn with.
                    self.scroll_for_drag(ui, &app, height, metrics);
                    let content_width = ui.available_width().min(1280.0);
                    ScrollArea::new()
                        .id("apple-music-page")
                        .content_width(content_width)
                        .insets(
                            spacing::SM,
                            if full_player {
                                spacing::XL
                            } else {
                                metrics.bottom_inset
                            },
                        )
                        .fade(0.0, 24.0)
                        .show(ui, |ui| self.draw_page(ui, &app, metrics));
                },
            );
        }

        if covered {
        } else if metrics.sidebar {
            self.draw_sidebar(ctx, &app, height);
        } else if !full_player {
            self.draw_compact_tabs(ctx, metrics);
        }
        if !full_player {
            // The sidebar already has an account entry.
            if !metrics.sidebar && !covered {
                self.draw_account_fab(ctx, &app);
            }
            if !covered {
                self.draw_player(ctx, &app, metrics);
            }
            self.draw_big_player(ctx, &app);
        }
        self.follow_fullscreen(ctx, !full_player);
        #[cfg(target_os = "linux")]
        self.handle_window_input(ctx, metrics);
        self.draw_window_buttons(ctx);
        chrome::set_title_bar_insets(84.0, if metrics.sidebar { 0.0 } else { 72.0 });
        // A carried row keeps the hand closed wherever the pointer goes.
        if self.track_drag.is_some() {
            ctx.cursor = rust_glass::context::Cursor::Grab;
        }
        drop(app);
        let confirming_playlist_delete = self.draw_playlist_deletion_confirmation(ctx);
        let confirming_track_delete = self.draw_track_deletion_confirmation(ctx);
        let showing_properties = self.draw_properties(ctx);
        if !confirming_playlist_delete && !confirming_track_delete && !showing_properties {
            self.handle_keyboard(ctx);
        }
    }
}

use rust_glass::App as AppTrait;

pub fn run(services: Arc<Services>) -> Result<(), String> {
    let (app, initial_task) = App::new(services);
    let saved_window_size = app.window_size;
    let window_size = saved_window_size.unwrap_or((1440.0, 900.0));
    // A saved size is a preference, not a reason to open off-screen or with
    // a transient platform size. Always fit the initial request to the monitor.
    let shrink_to_fit = true;
    // Never let the minimum override a size the user explicitly saved.
    let min_size = match saved_window_size {
        Some((width, height)) => (390.0_f32.min(width), 480.0_f32.min(height)),
        None => (390.0, 600.0),
    };
    let shared_app = Arc::new(Mutex::new(app));
    let (input, receiver) = tokio::sync::mpsc::unbounded_channel();
    let waker = Arc::new(Mutex::new(None));
    let pending_artwork = Arc::new(Mutex::new(Vec::new()));
    let initial_task = Task::batch([
        initial_task,
        Task::done(Message::LoadPlaylists),
        Task::done(Message::LoadCollections),
    ]);
    let dispatcher_app = shared_app.clone();
    let dispatcher_input = input.clone();
    let dispatcher_waker = waker.clone();
    let dispatcher_artwork = pending_artwork.clone();
    let (shutdown, shutdown_receiver) = oneshot::channel();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?;

    let dispatcher = std::thread::Builder::new()
        .name("apple-music-async-ui".into())
        .spawn(move || {
            runtime.block_on(dispatch_loop(
                dispatcher_app,
                dispatcher_input,
                receiver,
                dispatcher_waker,
                dispatcher_artwork,
                initial_task,
                shutdown_receiver,
            ));
        })
        .map_err(|error| error.to_string())?;

    let options = Options {
        title: "Apple Music".into(),
        size: window_size,
        decorations: !cfg!(any(target_os = "windows", target_os = "linux")),
        shrink_to_fit,
        min_size,
        icon: crate::app_icon::load(),
        // On Linux use the high-performance adapter and a 60 FPS delivery cap.
        low_power: !cfg!(target_os = "linux"),
        max_fps: cfg!(target_os = "linux").then_some(60),
        ..Options::default()
    };
    tracing::info!("starting native event loop");
    let session_app = shared_app.clone();
    let result = rust_glass::run(
        options,
        GlassApp {
            app: shared_app,
            input,
            waker,
            pending_artwork,
            lyrics_view: Default::default(),
            glow: Default::default(),
            covers: Default::default(),
            artwork_requested: Default::default(),
            window: None,
            window_maximized: false,
            last_window_size: None,
            seeking: false,
            nav_index: 0,
            library_tab: 0,
            text_editing: false,
            links_requested: None,
            playlist_view: Default::default(),
            big_player: Default::default(),
            card_motion: Default::default(),
            drag_reorder: None,
            track_drag: None,
            drag_rows: Vec::new(),
            playlist_deletion: None,
            track_deletion: None,
            properties: None,
        },
    );
    tracing::info!(?result, "native event loop returned");
    let _ = shutdown.send(());
    dispatcher
        .join()
        .map_err(|_| "dispatcher asincrono interrotto".to_string())?;
    // The dispatcher is stopped: no later tick can overwrite this final state.
    {
        let mut app = session_app.lock();
        app.save_config_if_changed();
        app.save_session_state();
    }
    result
}

#[cfg(test)]
mod preview_tests {
    use super::*;
    use rust_glass::headless::Headless;

    fn artwork() -> am_core::Artwork {
        am_core::Artwork {
            url_template: "preview://cover/{w}/{h}".into(),
            width: Some(256),
            height: Some(256),
        }
    }

    fn track(index: usize) -> am_core::Track {
        let titles = ["Velvet Lights", "Blue Hour", "Afterglow", "Night Drive"];
        am_core::Track {
            id: am_core::Id::new(format!("preview-{index}")),
            title: titles[index % titles.len()].into(),
            artist: "Studio Aurora".into(),
            album: "Chromatic Studies".into(),
            album_id: None,
            artist_id: None,
            artwork: Some(artwork()),
            duration_ms: Some(224_000),
            disc_number: Some(1),
            track_number: Some(index as u32 + 1),
            qualities: Vec::new(),
            has_lyrics: false,
            is_favourite: false,
            info: am_core::TrackInfo {
                explicit: index % 3 == 1,
                genre: Some("Elettronica".into()),
                audio: Some(if index % 4 == 3 {
                    am_core::AudioBadge::DolbyAtmos
                } else {
                    am_core::AudioBadge::Lossless
                }),
            },
        }
    }

    fn cover_pixels() -> Vec<u8> {
        let mut pixels = Vec::with_capacity(256 * 256 * 4);
        for y in 0..256 {
            for x in 0..256 {
                let dx = x as f32 - 188.0;
                let dy = y as f32 - 76.0;
                let rgb = if dx * dx + dy * dy < 110.0 * 110.0 {
                    [91, 134, 240]
                } else if x + y < 230 {
                    [232, 48, 138]
                } else {
                    [38, 30, 58]
                };
                pixels.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
            }
        }
        pixels
    }

    async fn services() -> Arc<Services> {
        let db = am_db::Db::open_memory().await.expect("preview database");
        let apple = Arc::new(parking_lot::RwLock::new(
            None::<Arc<am_applemusic::AppleClient>>,
        ));
        let config = am_config::Config::default();
        let (engine, events) = am_audio::Engine::spawn(am_audio::EngineConfig::default())
            .expect("preview audio engine");
        let root =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/ui-preview-state");
        let session = am_applemusic::SessionStore::new(root.join("session.json"));
        let key_source: Arc<dyn am_applemusic::KeySource> =
            Arc::new(am_applemusic::FpsKeySource::new(
                reqwest::Client::new(),
                session.clone(),
                root.join("fps.der"),
            ));
        Arc::new(Services {
            catalog: am_catalog::Catalog::with_shared(db, apple.clone()),
            engine,
            events: Mutex::new(events),
            config: Mutex::new(config),
            paths: am_config::Paths {
                config_file: root.join("config.toml"),
                data_dir: root.clone(),
                cache_dir: root.clone(),
                log_dir: root.clone(),
                artwork_cache: root.clone(),
                token_cache: root,
            },
            artwork_http: reqwest::Client::new(),
            platform: am_platform::PlatformInfo::current(),
            key_source,
            ram_cache: Arc::new(am_applemusic::RamCachePolicy::new(false)),
            apple,
            session,
            storefront: Mutex::new(am_core::Storefront::default()),
        })
    }

    #[test]
    fn a_small_cover_is_not_enlarged() {
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(256, 256)
            .write_to(&mut png, image::ImageFormat::Png)
            .expect("png");
        let cover = decode_artwork("small".into(), png.get_ref()).expect("decoded");
        assert_eq!(cover.image.dimensions(), (256, 256));
        assert!(decode_artwork("broken".into(), b"not an image").is_none());
    }

    #[tokio::test]
    async fn signed_artwork_variants_are_deduplicated() {
        let services = services().await;
        let (mut app, _) = App::new(services);
        let art = |signature: &str| {
            am_core::Artwork {
            url_template: format!(
                "https://store-033.blobstore.apple.com/sq/image?X-Amz-Date=20261220T120000Z&X-Amz-Signature={signature}"
            ),
            width: None,
            height: None,
        }
        };
        drop(app.dispatch(Message::PrefetchArtworks(vec![art("one"), art("two")])));
        assert_eq!(app.artwork_pending.len(), 1);
        drop(app.dispatch(Message::PrefetchArtworks(vec![art("three")])));
        assert_eq!(app.artwork_pending.len(), 1);
    }

    #[tokio::test]
    async fn account_sync_wakes_only_when_visible_data_changes() {
        let services = services().await;
        let (mut app, _) = App::new(services.clone());
        let snapshot = |pins| crate::AccountSyncSnapshot {
            playlists: Vec::new(),
            pins: Ok(pins),
            song_pins: None,
            library: None,
            favourites: None,
            open_playlist: None,
            open_playlist_edit_generation: 0,
        };

        let _ = app.dispatch(Message::AccountSyncLoaded {
            generation: 0,
            result: Ok(snapshot(Vec::new())),
        });
        assert!(!app.account_sync_changed);
        assert!(!should_wake_renderer(false, true, app.account_sync_changed));

        let _ = app.dispatch(Message::AccountSyncLoaded {
            generation: 0,
            result: Ok(snapshot(vec![("p.1".to_string(), None)])),
        });
        assert!(app.account_sync_changed);
        assert!(should_wake_renderer(false, true, app.account_sync_changed));

        assert!(!should_wake_renderer(true, false, false));
        assert!(should_wake_renderer(false, false, false));
        services.engine.shutdown();
    }

    #[tokio::test]
    async fn local_audio_badge_waits_for_file_measurement() {
        let services = services().await;
        let (mut app, _) = App::new(services.clone());
        let mut local = track(0);
        local.id = am_core::Id::new("local:1");
        // The advertised badge must not be enough for a local row.
        local.info.audio = Some(am_core::AudioBadge::Lossless);
        assert_eq!(app.audio_badge(&local), None);

        app.local_quality
            .insert(local.id.0.clone(), am_core::QualityTier::Standard);
        assert_eq!(app.audio_badge(&local), None);
        app.local_quality
            .insert(local.id.0.clone(), am_core::QualityTier::HiResLossless);
        assert_eq!(
            app.audio_badge(&local),
            Some(am_core::AudioBadge::HiResLossless)
        );
        services.engine.shutdown();
    }

    #[tokio::test]
    async fn settings_are_saved_without_a_button() {
        let mut services = services().await;
        let dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/autosave-test");
        std::fs::create_dir_all(&dir).expect("test directory");
        let path = dir.join("config.toml");
        Arc::get_mut(&mut services)
            .expect("sole owner")
            .paths
            .config_file = path.clone();
        std::fs::write(&path, "not valid toml [").expect("broken config");
        let (mut app, _) = App::new(services.clone());

        let _ = app.dispatch(Message::Tick);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "not valid toml [");

        let _ = app.dispatch(Message::ToggleTheme);
        let _ = app.dispatch(Message::Tick);
        let saved = am_config::Config::load_strict(&path).expect("saved config");
        assert_eq!(saved.ui.dark, app.dark);
        let backup = std::fs::read_to_string(path.with_extension("toml.bak")).unwrap();
        assert_eq!(backup, "not valid toml [");
        services.engine.shutdown();
    }

    fn preview_app(services: Arc<Services>) -> GlassApp {
        let (mut app, _) = App::new(services);
        let tracks = (0..4).map(track).collect::<Vec<_>>();
        app.library.tracks = tracks.clone();
        app.library.albums = (0..5)
            .map(|index| am_core::Album {
                id: am_core::Id::new(format!("album-{index}")),
                title: [
                    "Chromatic Studies",
                    "Soft Focus",
                    "Blue Hour",
                    "New Shapes",
                    "Afterglow",
                ][index]
                    .into(),
                artist: "Studio Aurora".into(),
                artwork: Some(artwork()),
                track_count: Some(4),
                release_date: None,
                best_quality: None,
            })
            .collect();
        app.now = tracks.first().cloned();
        app.duration_ms = tracks.first().and_then(|track| track.duration_ms);
        app.position_ms = 68_000;
        app.transport = am_audio::Transport::Paused;
        let (input, _receiver) = tokio::sync::mpsc::unbounded_channel();
        GlassApp {
            app: Arc::new(Mutex::new(app)),
            input,
            waker: Arc::new(Mutex::new(None)),
            pending_artwork: Arc::new(Mutex::new(Vec::new())),
            lyrics_view: Default::default(),
            glow: Default::default(),
            covers: Default::default(),
            artwork_requested: Default::default(),
            window: None,
            window_maximized: false,
            last_window_size: None,
            seeking: false,
            nav_index: 0,
            library_tab: 0,
            text_editing: false,
            links_requested: None,
            playlist_view: Default::default(),
            big_player: Default::default(),
            card_motion: Default::default(),
            drag_reorder: None,
            track_drag: None,
            drag_rows: Vec::new(),
            playlist_deletion: None,
            track_deletion: None,
            properties: None,
        }
    }

    fn render(app: &mut GlassApp, width: u32, height: u32, name: &str) {
        let mut headless = Headless::new(width, height, 1.0).expect("GPU headless renderer");
        app.setup(&mut headless.ctx);
        app.covers = Default::default();
        let cover = headless.ctx.add_image(256, 256, cover_pixels());
        let soft = lyrics::backdrop(&image::DynamicImage::ImageRgba8(
            image::RgbaImage::from_raw(256, 256, cover_pixels()).expect("cover"),
        ));
        let color = crate::song_tone::dominant(&soft);
        let soft = headless.ctx.add_image(64, 64, soft.into_raw());
        app.covers
            .insert("preview://cover/800/800".into(), cover, Some(soft));
        app.covers.set_color("preview://cover/800/800", color);
        // Long enough for the springs to settle.
        for _ in 0..90 {
            headless.step(app, 1.0 / 60.0, &[]);
        }
        headless.step(app, 1.0 / 60.0, &[]);
        headless.step(app, 1.0 / 60.0, &[]);
        let pixels = headless.pixels();
        let directory =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/ui-previews");
        std::fs::create_dir_all(&directory).expect("preview directory");
        image::save_buffer(
            directory.join(format!("{name}.png")),
            &pixels,
            width,
            height,
            image::ColorType::Rgba8,
        )
        .expect("save UI preview");
        assert!(pixels.iter().any(|channel| *channel != 255));
    }

    /// Renders the page with the track menu opened at `at`.
    fn render_menu(app: &mut GlassApp, width: u32, height: u32, at: Vec2, name: &str) {
        use rust_glass::input::Event;
        let mut headless = Headless::new(width, height, 1.0).expect("GPU headless renderer");
        app.setup(&mut headless.ctx);
        app.covers = Default::default();
        headless.step(app, 1.0 / 60.0, &[]);
        headless.step(app, 1.0 / 60.0, &[Event::PointerMoved(at)]);
        headless.step(app, 1.0 / 60.0, &[Event::SecondaryDown]);
        for _ in 0..60 {
            headless.step(app, 1.0 / 60.0, &[]);
        }
        let directory =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/ui-previews");
        image::save_buffer(
            directory.join(format!("{name}.png")),
            &headless.pixels(),
            width,
            height,
            image::ColorType::Rgba8,
        )
        .expect("save UI preview");
    }

    #[tokio::test]
    #[ignore = "requires a GPU; writes visual previews under target/ui-previews"]
    async fn render_liquid_glass_previews() {
        let services = services().await;
        let mut app = preview_app(services.clone());
        render(&mut app, 1440, 900, "desktop-light");
        app.app.lock().screen = Screen::Search;
        render(&mut app, 430, 860, "compact-search");
        app.app.lock().screen = Screen::Home;
        app.app.lock().dark = true;
        render(&mut app, 1280, 800, "desktop-dark");
        {
            let mut state = app.app.lock();
            state.dark = false;
            state.screen = Screen::Album("preview-album".into());
            state.detail_title = "Music, Fashion, Film".into();
            state.detail_tracks = state.library.tracks.clone();
            state.detail_artwork = Some(artwork());
        }
        render(&mut app, 390, 844, "compact-album");
        {
            let mut state = app.app.lock();
            state.screen = Screen::Favourites;
            state.favourites = state.library.tracks.clone();
            state.favourite_ids = state.favourites.iter().map(|t| t.id.0.clone()).collect();
            state.local_playlists = vec![am_db::Playlist {
                id: 1,
                name: "Viaggio d'estate".into(),
                description: None,
                apple_id: None,
                items: Vec::new(),
            }];
        }
        render(&mut app, 1440, 900, "desktop-favourites");
        render_menu(
            &mut app,
            1440,
            900,
            vec2(600.0, 250.0),
            "desktop-track-menu",
        );
        app.app.lock().screen = Screen::NewPlaylist;
        render(&mut app, 900, 600, "small-new-playlist");
        {
            let mut state = app.app.lock();
            state.screen = Screen::Playlists;
            state.local_covers.insert(1, artwork());
        }
        render(&mut app, 1440, 900, "desktop-playlists");
        {
            let mut state = app.app.lock();
            state.screen = Screen::Playlist("db:1".into());
            state.detail_title = "Viaggio d'estate".into();
            state.detail_tracks = state.library.tracks.clone();
            state.detail_artwork = Some(artwork());
            state.detail_loading = false;
            state.detail_playlist = Some(am_core::Playlist {
                id: am_core::Id::new("db:1"),
                name: "Viaggio d'estate".into(),
                description: Some("Le canzoni per la strada, dal mattino a notte.".into()),
                artwork: None,
                track_count: None,
                curator: Some("Apple Music".into()),
                modified: Some("2026-12-01T10:00:00Z".into()),
                copyright: None,
                editable: true,
            });
        }
        render(&mut app, 1440, 900, "desktop-playlist");
        {
            let mut state = app.app.lock();
            state.screen = Screen::Lyrics;
            state.lyrics = am_applemusic::lyrics::parse_ttml(&preview_lyrics());
            state.position_ms = 68_000;
        }
        render(&mut app, 1440, 900, "desktop-lyrics");
        render(&mut app, 430, 860, "compact-lyrics");
        app.app.lock().position_ms = 82_000;
        render(&mut app, 1280, 800, "desktop-lyrics-interlude");
        services.engine.shutdown();
    }

    #[tokio::test]
    #[ignore = "requires a GPU; writes visual previews under target/ui-previews"]
    async fn render_big_player_previews() {
        use rust_glass::input::Event;
        let services = services().await;
        let mut app = preview_app(services.clone());
        for dark in [false, true] {
            app.app.lock().dark = dark;
            app.app.lock().path.source = Some(am_core::SourceQuality::new(
                am_core::Codec::Alac,
                am_core::SampleKind::S24,
                96_000,
                am_core::ChannelLayout::Stereo,
            ));
            app.big_player = Default::default();
            let mut headless = Headless::new(1280, 800, 1.0).expect("GPU headless renderer");
            app.setup(&mut headless.ctx);
            app.covers = Default::default();
            let cover = headless.ctx.add_image(256, 256, cover_pixels());
            let soft = lyrics::backdrop(&image::DynamicImage::ImageRgba8(
                image::RgbaImage::from_raw(256, 256, cover_pixels()).expect("cover"),
            ));
            let color = crate::song_tone::dominant(&soft);
            let soft = headless.ctx.add_image(64, 64, soft.into_raw());
            app.covers
                .insert("preview://cover/800/800".into(), cover, Some(soft));
            app.covers.set_color("preview://cover/800/800", color);
            let metrics = Metrics::new(1280.0, 800.0);
            let side = metrics.player_height - 28.0;
            let over_cover = vec2(
                metrics.player_x + 214.0 + side * 0.5,
                metrics.player_y + metrics.player_height * 0.5,
            );
            let theme = if dark { "dark" } else { "light" };
            let mut step = |app: &mut GlassApp, events: &[Event], frames: usize| {
                headless.step(app, 1.0 / 60.0, events);
                for _ in 0..frames {
                    headless.step(app, 1.0 / 60.0, &[]);
                }
                headless.pixels()
            };
            let save = |pixels: Vec<u8>, name: &str| {
                let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../target/ui-previews");
                image::save_buffer(
                    directory.join(format!("{name}-{theme}.png")),
                    &pixels,
                    1280,
                    800,
                    image::ColorType::Rgba8,
                )
                .expect("save UI preview");
            };
            save(
                step(&mut app, &[Event::PointerMoved(over_cover)], 30),
                "player-arrow",
            );
            step(&mut app, &[Event::PointerDown], 1);
            save(step(&mut app, &[Event::PointerUp], 12), "big-player-glow");
            save(step(&mut app, &[], 150), "big-player");
        }
        services.engine.shutdown();
    }

    /// The immersive player in its moments and sizes. `AM_FRAME` may name a
    /// picture to stand in for the music video.
    #[tokio::test]
    #[ignore = "requires a GPU; writes visual previews under target/ui-previews"]
    async fn render_immersive_previews() {
        let services = services().await;
        services.config.lock().ui.player_style = am_config::PlayerStyle::Immersive;
        let mut app = preview_app(services.clone());
        {
            let mut state = app.app.lock();
            state.queue = [
                "Harbour Lights",
                "Lavender Hour",
                "Glasshouse",
                "The Colour Blue",
                "Say Less",
                "Ember",
                "In For It (feat. Nora Vale)",
                "Paper Lanterns",
                "The Long Way Home (feat. Studio Aurora)",
                "Undertow",
                "Slow Tide",
            ]
            .into_iter()
            .enumerate()
            .map(|(index, title)| am_core::Track {
                title: title.into(),
                id: am_core::Id::new(format!("queue-{index}")),
                artwork: (index % 4 != 1)
                    .then(|| am_core::Artwork {
                        url_template: format!("preview://queue{}/{{w}}/{{h}}", index % 4),
                        ..artwork()
                    })
                    .or_else(|| Some(artwork())),
                ..track(0)
            })
            .collect();
            state.queue_index = 1;
            state.now = state.queue.get(1).cloned();
            state.lyrics = am_applemusic::lyrics::parse_ttml(&preview_lyrics());
        }
        for (name, position, size, dark, playing) in [
            ("covers", 82_000, (1440, 900), false, false),
            ("words", 68_000, (1440, 900), true, true),
            ("cards", 63_900, (1280, 800), false, true),
            ("shout", 72_500, (900, 600), false, true),
            ("compact", 68_000, (430, 860), true, true),
            ("monitor", 68_000, (2560, 1440), true, true),
            ("monitor-covers", 82_000, (2560, 1440), true, false),
            ("long", 5_000, (1440, 900), false, true),
            ("long-compact", 5_000, (430, 860), false, true),
        ] {
            {
                let mut state = app.app.lock();
                if name.starts_with("long") {
                    // The fourth line is in capital letters.
                    state.lyrics = (1..=4)
                        .map(|begin| am_applemusic::lyrics::LyricLine {
                            begin: f64::from(begin),
                            text: "Extraordinarily yours".into(),
                            ..Default::default()
                        })
                        .collect();
                }
                state.position_ms = position;
                state.dark = dark;
                state.transport = if playing {
                    am_audio::Transport::Playing
                } else {
                    am_audio::Transport::Paused
                };
            }
            app.big_player = Default::default();
            app.big_player.open = true;
            let (width, height) = size;
            // The zoom of a full screen this large.
            let zoom = (height as f32 / 960.0).max(1.0);
            let mut headless =
                Headless::new(width, height, zoom).expect("GPU headless renderer");
            app.setup(&mut headless.ctx);
            app.covers = Default::default();
            let cover = headless.ctx.add_image(256, 256, cover_pixels());
            let soft = lyrics::backdrop(&image::DynamicImage::ImageRgba8(
                image::RgbaImage::from_raw(256, 256, cover_pixels()).expect("cover"),
            ));
            let color = crate::song_tone::dominant(&soft);
            let soft = headless.ctx.add_image(64, 64, soft.into_raw());
            app.covers
                .insert("preview://cover/800/800".into(), cover, Some(soft));
            app.covers.set_color("preview://cover/800/800", color);
            for (number, [r, g, b]) in [(0, [214, 206, 188]), (2, [58, 74, 120]), (3, [150, 70, 40])]
            {
                let shade = image::RgbaImage::from_fn(64, 64, |x, y| {
                    let k = 0.45 + 0.55 * ((x + y) as f32 / 126.0);
                    image::Rgba([r, g, b, 255].map(|c: u8| (f32::from(c) * k) as u8))
                });
                let shade = headless.ctx.add_image(64, 64, shade.into_raw());
                app.covers
                    .insert(format!("preview://queue{number}/800/800"), shade, None);
            }
            // Past the moment in which the covers follow a new song.
            for _ in 0..300 {
                headless.step(&mut app, 1.0 / 60.0, &[]);
                if let Ok(path) = std::env::var("AM_FRAME") {
                    if app.big_player.motion.image.is_none() && playing {
                        let frame = image::open(path).expect("AM_FRAME").to_rgba8();
                        let (w, h) = frame.dimensions();
                        app.big_player.motion.size = vec2(w as f32, h as f32);
                        app.big_player.motion.bands = big_player::black_band(w, h, frame.as_raw());
                        app.big_player.motion.image =
                            Some(headless.ctx.add_image(w, h, frame.into_raw()));
                    }
                }
            }
            assert!(app.big_player.covers, "the page below is still drawn");
            assert!(app.big_player.fullscreen, "it fills the monitor");
            if !playing {
                // Only the clock and the wait for the video may ask for frames.
                assert!(
                    !headless.ctx.wants_repaint(),
                    "paused, yet it keeps drawing"
                );
                let next = headless.ctx.repaint_deadline().unwrap_or(f64::INFINITY);
                assert!(next - headless.ctx.time > 0.15, "paused, yet it hurries");
            }
            save_preview(&headless, width, height, &format!("immersive-{name}"));
            use rust_glass::input::Event;
            if name == "words" {
                // The second row below the card, where the tilt shows it.
                let (input, mut sent) = tokio::sync::mpsc::unbounded_channel();
                app.input = input;
                for event in [
                    Event::PointerMoved(vec2(170.0, 372.0)),
                    Event::PointerDown,
                    Event::PointerUp,
                ] {
                    headless.step(&mut app, 1.0 / 60.0, &[event]);
                }
                let played = std::iter::from_fn(|| sent.try_recv().ok())
                    .any(|message| matches!(message, Message::PlayQueued(3)));
                assert!(played, "a row of the queue plays its song");
            }
            // The arrow over the bar closes it, and the page comes back.
            let (wide, tall) = (width as f32 / zoom, height as f32 / zoom);
            let bar = (wide - 32.0).min((wide * 0.46).max(900.0));
            let arrow = vec2((wide + bar) * 0.5 - 20.0, tall - 72.0 - 34.0 - 26.0);
            for event in [
                Event::PointerMoved(arrow),
                Event::PointerDown,
                Event::PointerUp,
            ] {
                headless.step(&mut app, 1.0 / 60.0, &[event]);
            }
            assert!(!app.big_player.open, "the arrow closes the player");
            for frame in 0..120 {
                headless.step(&mut app, 1.0 / 60.0, &[]);
                if frame == 10 && name == "words" {
                    save_preview(&headless, width, height, "immersive-closing");
                }
            }
            assert!(!app.big_player.covers && app.big_player.motion.image.is_none());
            assert!(!app.big_player.fullscreen, "the window comes back");
        }
        services.engine.shutdown();
    }

    /// The Home of the account saved on this computer, for a look at real shelves.
    #[tokio::test]
    #[ignore = "needs a GPU, a signed-in account in AM_SESSION and the network"]
    async fn render_live_home_preview() {
        let path = std::env::var("AM_SESSION").expect("AM_SESSION");
        let session = am_applemusic::SessionStore::new(path)
            .load()
            .expect("session");
        let client = am_applemusic::AppleClient::new(am_applemusic::ClientConfig {
            storefront: am_core::Storefront::new(session.storefront.clone().expect("storefront")),
            language: "it".into(),
            ..Default::default()
        })
        .expect("client");
        client.set_credentials(session.credentials());
        client
            .ensure_token(Duration::from_secs(600))
            .await
            .expect("token");
        let sections = client.home().await.expect("home");

        let services = services().await;
        let mut app = preview_app(services.clone());
        app.app.lock().dark = true;
        for (width, height, name) in [(1440, 2400, "home-live"), (430, 860, "home-live-compact")] {
            let mut headless = Headless::new(width, height, 1.0).expect("GPU headless renderer");
            app.setup(&mut headless.ctx);
            app.covers = Default::default();
            for item in sections
                .iter()
                .flat_map(|section| section.items.iter().take(5))
            {
                let Some(art) = &item.artwork else { continue };
                let url = artwork_cache_key(&art.sized(ARTWORK_THUMBNAIL_SIZE));
                let bytes = reqwest::get(&url)
                    .await
                    .expect("cover")
                    .bytes()
                    .await
                    .expect("cover bytes");
                let Some(decoded) = decode_artwork(url.clone(), &bytes) else {
                    continue;
                };
                let (w, h) = decoded.image.dimensions();
                let id = headless.ctx.add_image(w, h, decoded.image.into_raw());
                let _ = app.covers.insert(url, id, None);
            }
            app.app.lock().home.sections = sections.clone();
            for _ in 0..90 {
                headless.step(&mut app, 1.0 / 60.0, &[]);
            }
            image::save_buffer(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join(format!("../../target/ui-previews/{name}.png")),
                &headless.pixels(),
                width,
                height,
                image::ColorType::Rgba8,
            )
            .expect("save UI preview");
        }
        services.engine.shutdown();
    }

    /// Invented lines: word timing, a background vocal, a duet voice and a gap.
    fn preview_lyrics() -> String {
        let line = |begin: f64, voice: &str, words: &str, extra: &str| {
            let spans: Vec<String> = words
                .split(' ')
                .enumerate()
                .map(|(index, word)| {
                    let from = begin + index as f64 * 0.6;
                    format!(r#"<span begin="{from}" end="{}">{word}</span>"#, from + 0.6)
                })
                .collect();
            format!(
                r#"<p begin="{begin}" end="{}" ttm:agent="{voice}">{}{extra}</p>"#,
                begin + 4.0,
                spans.join(" ")
            )
        };
        [
            line(58.0, "v1", "Paper lanterns over the quiet harbour", ""),
            line(62.0, "v1", "We count the windows one by one", ""),
            line(
                66.0,
                "v1",
                "And every light is calling me back home tonight",
                r#"<span ttm:role="x-bg"><span begin="68" end="69">(back</span> <span begin="69" end="70">home)</span></span>"#,
            ),
            line(70.0, "v2", "I kept a candle for you", ""),
            line(74.0, "v1", "Slow tide, silver morning", ""),
            line(90.0, "v1", "The harbour wakes again", ""),
            line(94.0, "v1", "And I am already there", ""),
        ]
        .concat()
    }

    /// A whole drag, from the press to the database: the row is picked up,
    /// lands under the pointer, the move reaches the playlist, and a drag
    /// held on the bottom edge scrolls the page by itself. Writes previews
    /// under `target/ui-previews`.
    #[tokio::test]
    #[ignore = "requires a GPU; writes visual previews under target/ui-previews"]
    async fn a_drag_reorders_a_playlist_and_the_page_scrolls_itself() {
        use rust_glass::input::Event;

        let services = services().await;
        // Thirty songs in a local playlist, so the page has to scroll.
        let db = services.catalog.db().clone();
        let playlist_row = db
            .create_playlist("Viaggio d'estate", None)
            .await
            .expect("create playlist");
        for index in 0..30 {
            db.append_playlist_item(playlist_row, "track", &format!("preview-{index}"))
                .await
                .expect("add track");
        }
        let (input, mut messages) = tokio::sync::mpsc::unbounded_channel();
        let (mut state, _) = App::new(services.clone());
        state.screen = Screen::Playlist("db:1".into());
        state.detail_title = "Viaggio d'estate".into();
        state.detail_tracks = (0..30).map(track).collect();
        state.detail_loading = false;
        state.detail_playlist = Some(am_core::Playlist {
            id: am_core::Id::new("db:1"),
            name: "Viaggio d'estate".into(),
            description: None,
            artwork: None,
            track_count: Some(30),
            curator: None,
            modified: None,
            copyright: None,
            editable: true,
        });
        let mut app = GlassApp {
            app: Arc::new(Mutex::new(state)),
            input,
            waker: Arc::new(Mutex::new(None)),
            pending_artwork: Arc::new(Mutex::new(Vec::new())),
            lyrics_view: Default::default(),
            glow: Default::default(),
            covers: Default::default(),
            artwork_requested: Default::default(),
            window: None,
            window_maximized: false,
            last_window_size: None,
            seeking: false,
            nav_index: 0,
            library_tab: 0,
            text_editing: false,
            links_requested: None,
            playlist_view: Default::default(),
            big_player: Default::default(),
            card_motion: Default::default(),
            drag_reorder: None,
            track_drag: None,
            drag_rows: Vec::new(),
            playlist_deletion: None,
            track_deletion: None,
            properties: None,
        };
        let mut headless = Headless::new(1440, 900, 1.0).expect("GPU headless renderer");
        app.setup(&mut headless.ctx);
        let _ = app.covers.insert(
            "preview://cover/800/800".into(),
            headless.ctx.add_image(256, 256, cover_pixels()),
            None,
        );
        headless.step(&mut app, 1.0 / 60.0, &[]);
        let rows = app.drag_rows.clone();
        assert_eq!(rows.len(), 30, "the rows of the playlist are measured");

        // The third row is pressed and carried onto the sixth one.
        let picked = rows[2].1.center();
        headless.step(&mut app, 1.0 / 60.0, &[Event::PointerMoved(picked)]);
        headless.step(&mut app, 1.0 / 60.0, &[Event::PointerDown]);
        headless.step(
            &mut app,
            1.0 / 60.0,
            &[Event::PointerMoved(picked + vec2(0.0, 60.0))],
        );
        let drag = app.track_drag.clone().expect("the row is picked up");
        assert_eq!(drag.from, 2);
        assert_eq!(drag.playlist, "db:1");
        // Over the upper half of the sixth row: the line sits over it.
        let over = rows[5].1.center() - vec2(0.0, 12.0);
        headless.step(&mut app, 1.0 / 60.0, &[Event::PointerMoved(over)]);
        assert_eq!(
            app.track_drag.as_ref().expect("carried").target,
            5,
            "the line sits under the sixth row"
        );
        save_preview(&headless, 1440, 900, "desktop-playlist-drag");
        headless.step(&mut app, 1.0 / 60.0, &[Event::PointerUp]);
        assert!(app.track_drag.is_none(), "the drop ends the drag");
        let message = messages.try_recv().expect("the move is sent");
        let Message::PlaylistEdit(edit) = &message else {
            panic!("a move was expected: {message:?}");
        };
        let crate::playlist_edit::PlaylistEdit::Reorder { playlist, from, to } = edit else {
            panic!("a move was expected: {message:?}");
        };
        assert_eq!((playlist.as_str(), *from, *to), ("db:1", 2, 5));
        {
            let mut state = app.app.lock();
            state.dispatch(message).spawn(app.input.clone());
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        {
            let state = app.app.lock();
            assert_eq!(state.detail_tracks[5].id.0, "preview-2");
            assert_eq!(state.detail_tracks[2].id.0, "preview-3");
        }
        let items = db.playlist_items(playlist_row).await.expect("items");
        assert_eq!(items[5].1, "preview-2");

        // The same row again, held on the bottom edge: the page scrolls by
        // itself, faster and faster.
        headless.step(
            &mut app,
            1.0 / 60.0,
            &[Event::PointerMoved(rows[2].1.center())],
        );
        headless.step(&mut app, 1.0 / 60.0, &[Event::PointerDown]);
        let edge = vec2(rows[2].1.center().x, 750.0);
        headless.step(&mut app, 1.0 / 60.0, &[Event::PointerMoved(edge)]);
        let before = app.drag_rows[10].1.min.y;
        for _ in 0..120 {
            headless.step(&mut app, 1.0 / 60.0, &[]);
        }
        let drag = app.track_drag.as_ref().expect("still carried");
        assert!(
            drag.zone > 1.0,
            "the edge zone has been held: {}",
            drag.zone
        );
        let after = app.drag_rows[10].1.min.y;
        assert!(
            after < before - 100.0,
            "the page scrolled by itself: {before} -> {after}"
        );
        save_preview(&headless, 1440, 900, "desktop-playlist-drag-scroll");
        headless.step(&mut app, 1.0 / 60.0, &[Event::PointerUp]);
        services.engine.shutdown();
    }

    /// The Properties window of a song of the account's library, with the tags
    /// of the server in the form.
    #[tokio::test]
    #[ignore = "requires a GPU; writes visual previews under target/ui-previews"]
    async fn render_properties_previews() {
        use crate::track_menu::{PropertiesData, TrackMenuMessage};
        let services = services().await;
        let mut app = preview_app(services.clone());
        let song = track(0);
        for (tab, name) in [
            (0, "properties-details"),
            (1, "properties-artwork"),
            (2, "properties-lyrics"),
            (3, "properties-options"),
        ] {
            let data = PropertiesData {
                track: song.clone(),
                props: Default::default(),
                plays: 3,
                last_play: None,
                local: None,
                cloud: crate::track_sync::CloudState::Ready(Box::new(
                    am_cloudsync::track_tags::TrackTags {
                        cloud_id: 1,
                        title: "Titolo sul server".into(),
                        artist: "Artista sul server".into(),
                        rating: 80,
                        catalog_id: Some(1),
                        lyrics: "Prima riga\nSeconda riga".into(),
                        start_ms: 12_000,
                        equalizer: "#!#109#!#".into(),
                        ..Default::default()
                    },
                )),
            };
            let _ =
                app.app
                    .lock()
                    .dispatch(Message::TrackMenu(TrackMenuMessage::PropertiesLoaded(
                        Box::new(data),
                    )));
            let mut window = properties::PropertiesWindow::new(song.clone());
            window.tab = tab;
            app.properties = Some(window);
            render(&mut app, 1280, 800, name);
        }
        services.engine.shutdown();
    }

    fn save_preview(headless: &Headless, width: u32, height: u32, name: &str) {
        let directory =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/ui-previews");
        std::fs::create_dir_all(&directory).expect("preview directory");
        image::save_buffer(
            directory.join(format!("{name}.png")),
            &headless.pixels(),
            width,
            height,
            image::ColorType::Rgba8,
        )
        .expect("save UI preview");
    }
}
