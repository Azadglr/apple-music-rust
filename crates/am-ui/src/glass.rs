use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use rust_glass::prelude::*;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use tokio::sync::oneshot;

use crate::theme::{self, colors, rounded, spacing, typography, Metrics};
use crate::widgets;
use crate::{
    App, Message, Repeat, Screen, Services, Task, ARTWORK_DETAIL_SIZE, ARTWORK_THUMBNAIL_SIZE,
};
use rust_glass::Waker;

const NAV_ITEMS: [(Icon, &str); 5] = [
    (Icon::Home, "Home"),
    (Icon::Grid, "Scopri"),
    (Icon::Music, "Libreria"),
    (Icon::Layers, "Coda"),
    (Icon::Search, "Cerca"),
];

struct Genre {
    label: &'static str,
    query: &'static str,
    color: Color,
    icon: Icon,
}

struct HeroContent<'a> {
    eyebrow: &'a str,
    title: &'a str,
    subtitle: &'a str,
    color: Color,
    action: &'a str,
    destination: Screen,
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

type SharedApp = Arc<Mutex<App>>;
type SharedWaker = Arc<Mutex<Option<Waker>>>;
type PendingArtwork = Arc<Mutex<Vec<(String, Vec<u8>)>>>;

fn dispatch_message(
    app: &SharedApp,
    input: &UnboundedSender<Message>,
    waker: &SharedWaker,
    pending_artwork: &PendingArtwork,
    message: Message,
) {
    match &message {
        Message::ArtworkLoaded { url, bytes } => {
            pending_artwork.lock().push((url.clone(), bytes.clone()));
        }
        Message::ArtworksLoaded(artworks) => {
            pending_artwork.lock().extend(artworks.iter().cloned());
        }
        _ => {}
    }

    let is_tick = matches!(message, Message::Tick);
    let before = {
        let app = app.lock();
        (
            app.transport,
            app.position_ms,
            app.status.clone(),
            app.error.clone(),
        )
    };
    let task = app.lock().update(message);
    let changed = {
        let app = app.lock();
        before
            != (
                app.transport,
                app.position_ms,
                app.status.clone(),
                app.error.clone(),
            )
    };
    if !is_tick || changed {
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
            _ = &mut shutdown => break,
            message = receiver.recv() => {
                let Some(message) = message else { break };
                dispatch_message(&app, &input, &waker, &pending_artwork, message);
            }
            _ = ticks.tick() => {
                dispatch_message(&app, &input, &waker, &pending_artwork, Message::Tick);
            }
        }
    }
}

struct GlassApp {
    app: SharedApp,
    input: UnboundedSender<Message>,
    waker: SharedWaker,
    pending_artwork: PendingArtwork,
    images: HashMap<String, ImageId>,
    artwork_requested: HashSet<String>,
    ambient: Option<ImageId>,
    seeking: bool,
    nav_index: usize,
    library_tab: usize,
    text_editing: bool,
}

impl GlassApp {
    fn send(&self, message: Message) {
        let _ = self.input.send(message);
    }

    fn artwork(&self, artwork: Option<&am_core::Artwork>) -> Option<ImageId> {
        let artwork = artwork?;
        self.images
            .get(&artwork.sized(ARTWORK_DETAIL_SIZE))
            .or_else(|| self.images.get(&artwork.sized(ARTWORK_THUMBNAIL_SIZE)))
            .copied()
    }

    fn upload_artwork(&mut self, ctx: &mut Context) {
        let pending = std::mem::take(&mut *self.pending_artwork.lock());
        for (url, bytes) in pending {
            if self.images.contains_key(&url) {
                continue;
            }
            let Ok(decoded) = image::load_from_memory(&bytes) else {
                continue;
            };
            let image = decoded.thumbnail(512, 512).to_rgba8();
            let (width, height) = image.dimensions();
            let id = ctx.add_image(width, height, image.into_raw());
            self.images.insert(url, id);
        }
    }

    /// Requests a thumbnail once, when its row actually enters the viewport.
    /// Large playlists therefore cost a handful of image requests, not thousands.
    fn request_visible_artwork(&mut self, visible: bool, artwork: Option<&am_core::Artwork>) {
        let Some(artwork) = artwork.filter(|_| visible) else {
            return;
        };
        if self.artwork(Some(artwork)).is_some() {
            return;
        }
        let key = artwork.sized(ARTWORK_THUMBNAIL_SIZE);
        if self.artwork_requested.insert(key) {
            self.send(Message::PrefetchArtworks(vec![artwork.clone()]));
        }
    }

    fn make_ambient(&mut self, ctx: &mut Context) {
        // A flat, duotone editorial composition gives the sidebar something real
        // to refract even before the first cover has been downloaded.
        let (width, height) = (160, 512);
        let mut pixels = Vec::with_capacity(width * height * 4);
        let shapes = [
            (12.0, 88.0, 104.0, [240, 80, 127]),
            (154.0, 270.0, 126.0, [91, 134, 240]),
            (18.0, 470.0, 110.0, [230, 184, 0]),
        ];
        for y in 0..height {
            for x in 0..width {
                let mut rgb = [242, 242, 247];
                for (cx, cy, radius, color) in shapes {
                    let dx = x as f32 - cx;
                    let dy = y as f32 - cy;
                    if dx * dx + dy * dy < radius * radius {
                        rgb = color;
                    }
                }
                pixels.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
            }
        }
        self.ambient = Some(ctx.add_image(width as u32, height as u32, pixels));
    }

    fn destination(index: usize) -> Screen {
        match index {
            0 => Screen::Home,
            1 => Screen::Browse,
            2 => Screen::Library,
            3 => Screen::Queue,
            _ => Screen::Search,
        }
    }

    fn sync_nav(&mut self, screen: &Screen) {
        let index = match screen {
            Screen::Home => Some(0),
            Screen::Browse => Some(1),
            Screen::Library => Some(2),
            Screen::Queue => Some(3),
            Screen::Search => Some(4),
            _ => None,
        };
        if let Some(index) = index {
            self.nav_index = index;
        }
    }

    fn draw_sidebar(&mut self, ctx: &mut Context, app: &App, height: f32) {
        let area = rect(16.0, 16.0, 224.0, (height - 32.0).max(300.0));
        if let Some(image) = self.ambient {
            ctx.background().image(
                area,
                Corner::Radius(28.0),
                image,
                rect(0.0, 0.0, 1.0, 1.0),
                Color::white(if app.dark { 0.25 } else { 0.65 }),
            );
        }
        let mut selected = self.nav_index;
        Panel::new("liquid-sidebar", area)
            .material(theme::raised(app.dark))
            .padding(16.0)
            .show(ctx, |ui| {
                ui.spacing = spacing::MD;
                ui.horizontal(|ui| {
                    let icon = ui.allocate(vec2(28.0, 28.0));
                    ui.painter()
                        .icon(icon.center(), 25.0, Icon::Music, colors::SYSTEM_BLUE);
                    ui.styled_text(
                        "Music",
                        TextStyle::new(23.0).weight(Weight::Bold),
                        ui.surface.text_color(),
                    );
                });
                ui.space(spacing::XXL);
                nav_list(ui, &mut selected, &NAV_ITEMS);
                let spacer = (ui.available_height() - 104.0).max(spacing::XL);
                ui.space(spacer);
                if widgets::plain_button(ui, "Account", Icon::User).clicked() {
                    self.send(Message::Navigate(Screen::Account));
                }
                if widgets::plain_button(ui, "Impostazioni", Icon::Gear).clicked() {
                    self.send(Message::Navigate(Screen::Settings));
                }
                ui.space(spacing::SM);
                ui.caption("Apple Music · Liquid Glass");
            });
        if selected != self.nav_index {
            self.nav_index = selected;
            self.send(Message::Navigate(Self::destination(selected)));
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
                    surface.text_color(),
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

    fn draw_player(&mut self, ctx: &mut Context, app: &App, metrics: Metrics) {
        let area = rect(
            metrics.player_x,
            metrics.player_y,
            metrics.player_width,
            metrics.player_height,
        );
        let duration = app.duration_ms().unwrap_or(1).max(1) as f32;
        let fraction = app.position_ms() as f32 / duration;
        Panel::new("glass-mini-player", area)
            .corner(Corner::Capsule)
            .material(theme::regular(app.dark))
            .padding(if metrics.compact { 8.0 } else { 10.0 })
            .adaptive()
            .show(ctx, |ui| {
                ui.spacing = spacing::SM;
                let inner = ui.available_width();
                let medium = inner >= 590.0;
                let wide = inner >= 820.0;
                let art_size = if metrics.compact { 42.0 } else { 48.0 };
                let text_width = if wide {
                    205.0
                } else if medium {
                    170.0
                } else {
                    (inner - art_size - 112.0).max(90.0)
                };
                ui.horizontal(|ui| {
                    if let Some(track) = app.now.as_ref() {
                        self.draw_art(ui, track.artwork.as_ref(), art_size);
                        ui.vertical(text_width, |ui| {
                            ui.strong(&widgets::fitted(&track.title, text_width, 16.0));
                            ui.secondary(&widgets::fitted(&track.artist, text_width, 14.0));
                        });
                    } else {
                        self.draw_art(ui, None, art_size);
                        ui.vertical(text_width, |ui| {
                            ui.strong("Apple Music");
                            ui.secondary("Scegli un brano per iniziare");
                        });
                    }

                    ui.add_enabled(app.now.is_some(), |ui| {
                        if !metrics.compact && widgets::plain_icon(ui, Icon::Backward).clicked() {
                            self.send(Message::Previous);
                        }
                        let playing = app.transport == am_audio::Transport::Playing;
                        if widgets::plain_icon(ui, if playing { Icon::Pause } else { Icon::Play })
                            .clicked()
                        {
                            self.send(Message::TogglePlay);
                        }
                        if widgets::plain_icon(ui, Icon::Forward).clicked() {
                            self.send(Message::Next);
                        }
                    });

                    if medium {
                        let reserved = if wide { 250.0 } else { 62.0 };
                        let slider_width =
                            (inner - text_width - art_size - 190.0 - reserved).clamp(90.0, 360.0);
                        ui.vertical(slider_width, |ui| {
                            let mut position = app.position_ms() as f32;
                            let scrubber = ui.add(
                                Slider::new(&mut position, 0.0..=duration)
                                    .width(slider_width)
                                    .tint(colors::SYSTEM_BLUE),
                            );
                            if scrubber.changed() {
                                self.seeking = true;
                                self.send(Message::ScrubberMoved(position));
                            } else if self.seeking && !scrubber.held {
                                self.seeking = false;
                                self.send(Message::SeekReleased);
                            }
                            if wide {
                                ui.horizontal(|ui| {
                                    ui.caption(&am_platform::format_duration(Some(
                                        app.position_ms(),
                                    )));
                                    ui.caption(&am_platform::format_duration(app.duration_ms()));
                                });
                            }
                        });
                    }

                    if wide {
                        let mut volume = app.volume;
                        let icon = ui.allocate(vec2(24.0, 24.0));
                        let icon_color = ui.surface.text_color();
                        ui.painter()
                            .icon(icon.center(), 19.0, Icon::Volume, icon_color);
                        if ui
                            .add(Slider::new(&mut volume, 0.0..=1.0).width(82.0))
                            .changed()
                        {
                            self.send(Message::SetVolume(volume));
                        }
                        if widgets::plain_icon(ui, Icon::Layers).clicked() {
                            self.send(Message::Navigate(Screen::Queue));
                        }
                    }
                    if !metrics.compact && widgets::plain_icon(ui, Icon::Window).clicked() {
                        self.send(Message::Navigate(Screen::FullPlayer));
                    }
                });
                let progress = rect(
                    area.min.x + 28.0,
                    area.max.y - 4.0,
                    (area.width() - 56.0).max(0.0),
                    2.0,
                );
                widgets::playback_progress(ui, progress, fraction, app.dark);
            });
    }

    fn draw_art(&self, ui: &mut Ui, artwork: Option<&am_core::Artwork>, size: f32) {
        let area = ui.allocate(vec2(size, size));
        let image = self.artwork(artwork);
        widgets::cover(ui, area, image, rounded::SMALL_COVER, ui.ctx.theme.dark);
    }

    fn draw_page(&mut self, ui: &mut Ui, app: &App, metrics: Metrics) {
        match &app.screen {
            Screen::Home => self.draw_home(ui, app, metrics),
            Screen::Browse => self.draw_browse(ui, app, metrics),
            Screen::Search => self.draw_search(ui, app, metrics),
            Screen::Library => self.draw_library(ui, app, metrics),
            Screen::Album(_) | Screen::Playlist(_) | Screen::Artist(_) => {
                self.draw_detail(ui, app, metrics)
            }
            Screen::Queue => self.draw_queue(ui, app),
            Screen::Lyrics => self.draw_lyrics(ui, app),
            Screen::Settings => self.draw_settings(ui, app),
            Screen::Devices => self.draw_devices(ui, app),
            Screen::Diagnostics => self.draw_diagnostics(ui, app),
            Screen::Account => self.draw_account(ui, app),
            Screen::FullPlayer => self.draw_full_player(ui, app),
        }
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

    fn hero(&self, ui: &mut Ui, app: &App, content: HeroContent<'_>) {
        let HeroContent {
            eyebrow,
            title,
            subtitle,
            color,
            action,
            destination,
        } = content;
        let width = ui.available_width();
        let height = if width < 560.0 { 300.0 } else { 264.0 };
        let area = ui.allocate(vec2(width, height));
        ui.painter()
            .fill(area, Corner::Radius(rounded::TILE), color);
        let show_cover = width >= 660.0;
        let artwork = app
            .now
            .as_ref()
            .and_then(|track| track.artwork.as_ref())
            .or_else(|| {
                app.library
                    .albums
                    .first()
                    .and_then(|album| album.artwork.as_ref())
            });
        if show_cover {
            let size = height - 32.0;
            let cover_area = rect(area.max.x - size - 16.0, area.min.y + 16.0, size, size);
            widgets::cover(ui, cover_area, self.artwork(artwork), rounded::TILE, true);
        } else {
            ui.painter().icon(
                vec2(area.max.x - 46.0, area.min.y + 52.0),
                128.0,
                Icon::Music,
                Color::white(0.16),
            );
        }
        let text_width = if show_cover {
            width - height - 64.0
        } else {
            width - 48.0
        };
        widgets::text(
            ui,
            area.min + vec2(24.0, 24.0),
            eyebrow,
            12.0,
            Weight::Semibold,
            Color::white(0.74),
        );
        let title_layout = ui.layout_text(
            title,
            &TextStyle::new(if width < 560.0 { 30.0 } else { 34.0 })
                .weight(Weight::Bold)
                .wrap(text_width.max(120.0)),
        );
        ui.painter().text(
            area.min + vec2(24.0, 66.0),
            &title_layout,
            colors::LABEL_ON_COLOR,
        );
        let subtitle_layout =
            ui.layout_text(subtitle, &TextStyle::new(16.0).wrap(text_width.max(120.0)));
        ui.painter().text(
            area.min + vec2(24.0, 78.0 + title_layout.size.y),
            &subtitle_layout,
            Color::white(0.78),
        );
        ui.in_rect(
            "hero-action",
            rect(area.min.x + 24.0, area.max.y - 68.0, 190.0, 48.0),
            |ui| {
                if ui
                    .add(Button::new(action).icon(Icon::ChevronRight).clear())
                    .clicked()
                {
                    self.send(Message::Navigate(destination));
                }
            },
        );
        ui.space(spacing::XXL);
    }

    fn draw_home(&mut self, ui: &mut Ui, app: &App, metrics: Metrics) {
        widgets::page_title(ui, "Ascolta", Some("Il tuo mondo, in musica."), app.dark);
        self.hero(
            ui,
            app,
            HeroContent {
                eyebrow: "APPLE MUSIC",
                title: "La musica, al centro.",
                subtitle: "Copertine, artisti e storie sonore: tutto il resto resta sullo sfondo.",
                color: colors::CONTENT_MAGENTA,
                action: "Esplora ora",
                destination: Screen::Browse,
            },
        );
        widgets::section_title(ui, "Esplora per genere", app.dark);
        self.draw_genres(ui, metrics, 4);
        if !app.library.albums.is_empty() {
            ui.space(spacing::XXL);
            widgets::section_title(ui, "Aggiunti di recente", app.dark);
            self.draw_albums(ui, &app.library.albums, 10, metrics);
        } else {
            ui.space(spacing::XXL);
            widgets::empty_state(
                ui,
                "La tua libreria inizia qui",
                "Importa la tua musica oppure esplora il catalogo Apple Music.",
                app.dark,
            );
            ui.space(spacing::MD);
            if ui
                .add(Button::new("Importa musica").icon(Icon::Folder))
                .clicked()
            {
                self.send(Message::Navigate(Screen::Settings));
            }
        }
        if !app.playlists.is_empty() {
            ui.space(spacing::XXL);
            widgets::section_title(ui, "Le tue playlist", app.dark);
            self.draw_playlists(ui, &app.playlists, 5, metrics);
        }
    }

    fn draw_browse(&mut self, ui: &mut Ui, app: &App, metrics: Metrics) {
        widgets::page_title(
            ui,
            "Scopri",
            Some("Nuova musica, senza distrazioni."),
            app.dark,
        );
        self.hero(
            ui,
            app,
            HeroContent {
                eyebrow: "IN EVIDENZA",
                title: "Trova il tuo prossimo album.",
                subtitle: "Dal primo brano all’ultimo, con tutto lo spazio che la musica merita.",
                color: colors::CONTENT_BLUE,
                action: "Cerca nel catalogo",
                destination: Screen::Search,
            },
        );
        widgets::section_title(ui, "Sfoglia per genere", app.dark);
        self.draw_genres(ui, metrics, usize::MAX);
        if !app.library.albums.is_empty() {
            ui.space(spacing::XXL);
            widgets::section_title(ui, "Dalla tua libreria", app.dark);
            self.draw_albums(ui, &app.library.albums, 15, metrics);
        }
    }

    fn draw_search(&mut self, ui: &mut Ui, app: &App, metrics: Metrics) {
        widgets::page_title(ui, "Cerca", None, app.dark);
        let mut query = app.search.clone();
        let width = ui.available_width();
        let field_width = (width - 112.0).max(150.0);
        let mut submit = false;
        ui.horizontal(|ui| {
            let edit = widgets::search_field(ui, &mut query, field_width);
            self.text_editing |= edit.response.focused;
            if edit.response.changed() {
                self.send(Message::SearchChanged(query.clone()));
            }
            submit = edit.submitted;
            if ui.add(Button::new("Cerca").icon(Icon::Search)).clicked() {
                submit = true;
            }
        });
        if submit {
            self.send(Message::SearchSubmitted);
        }

        if let Some(results) = &app.results {
            let empty = results.tracks.is_empty()
                && results.albums.is_empty()
                && results.playlists.is_empty();
            if empty {
                ui.space(spacing::XXL);
                widgets::empty_state(
                    ui,
                    "Nessun risultato",
                    "Prova con un artista, un brano o un genere diverso.",
                    app.dark,
                );
                return;
            }
            if !results.tracks.is_empty() {
                ui.space(spacing::XXL);
                widgets::section_title(ui, "Brani", app.dark);
                self.draw_tracks(ui, &results.tracks, 30, app);
            }
            if !results.albums.is_empty() {
                ui.space(spacing::XXL);
                widgets::section_title(ui, "Album", app.dark);
                self.draw_albums(ui, &results.albums, 15, metrics);
            }
            if !results.playlists.is_empty() {
                ui.space(spacing::XXL);
                widgets::section_title(ui, "Playlist", app.dark);
                self.draw_playlists(ui, &results.playlists, 10, metrics);
            }
        } else {
            ui.space(spacing::XXL);
            widgets::section_title(ui, "Sfoglia per genere", app.dark);
            self.draw_genres(ui, metrics, usize::MAX);
        }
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

    fn draw_detail(&mut self, ui: &mut Ui, app: &App, metrics: Metrics) {
        let width = ui.available_width();
        let height = if metrics.compact { 330.0 } else { 290.0 };
        let area = ui.allocate(vec2(width, height));
        let artwork = self.artwork(app.detail_artwork.as_ref());
        if artwork.is_some() {
            widgets::cover(ui, area, artwork, rounded::TILE, app.dark);
        } else {
            ui.painter()
                .fill(area, Corner::Radius(rounded::TILE), colors::CONTENT_PURPLE);
            ui.painter().icon(
                area.center(),
                height * 0.65,
                Icon::Music,
                Color::white(0.18),
            );
        }
        // The only gradient in the interface: a photographic scrim for legibility.
        ui.painter().gradient(
            area,
            Corner::Radius(rounded::TILE),
            Color::TRANSPARENT,
            colors::canvas(app.dark).alpha(0.96),
            vec2(0.0, 1.0),
        );
        ui.in_rect(
            "detail-back",
            rect(area.min.x + 16.0, area.min.y + 16.0, 48.0, 48.0),
            |ui| {
                if ui
                    .add(Button::icon_only(Icon::ChevronLeft).clear())
                    .clicked()
                {
                    self.send(Message::Back);
                }
            },
        );
        let title = if app.detail_title.is_empty() {
            "Dettagli"
        } else {
            &app.detail_title
        };
        let artist = app
            .detail_tracks
            .first()
            .map(|track| track.artist.as_str())
            .unwrap_or("Apple Music");
        widgets::text(
            ui,
            vec2(area.min.x + 24.0, area.max.y - 112.0),
            &widgets::fitted(title, width - 48.0, typography::TITLE_ALBUM),
            typography::TITLE_ALBUM,
            Weight::Bold,
            colors::label(app.dark),
        );
        widgets::text(
            ui,
            vec2(area.min.x + 24.0, area.max.y - 76.0),
            artist,
            typography::SUBTITLE,
            Weight::Regular,
            colors::secondary(app.dark),
        );
        let quality = app
            .detail_tracks
            .iter()
            .find_map(|track| track.tier().badge());
        let meta = if app.detail_loading {
            format!("{} brani · caricamento…", app.detail_tracks.len())
        } else {
            match quality {
                Some(quality) => format!("{} brani · {quality}", app.detail_tracks.len()),
                None => format!("{} brani · Apple Music", app.detail_tracks.len()),
            }
        };
        widgets::text(
            ui,
            vec2(area.min.x + 24.0, area.max.y - 38.0),
            &meta,
            typography::META,
            Weight::Semibold,
            colors::secondary(app.dark),
        );

        ui.space(spacing::XL);
        let play_width = (width - 152.0).clamp(140.0, 230.0);
        ui.horizontal_centered(|ui| {
            ui.add_enabled(!app.detail_tracks.is_empty(), |ui| {
                let old_height = ui.ctx.theme.control_height;
                ui.ctx.theme.control_height = 64.0;
                if ui.add(Button::icon_only(Icon::Flash).clear()).clicked() {
                    self.send(Message::ToggleShuffle);
                }
                if widgets::solid_button(ui, "Play", Icon::Play, play_width).clicked() {
                    self.send(Message::PlayTracks {
                        tracks: app.detail_tracks.clone(),
                        start: 0,
                    });
                }
                if ui.add(Button::icon_only(Icon::Plus).clear()).clicked() {
                    self.send(Message::QueueAdd(app.detail_tracks.clone()));
                }
                ui.ctx.theme.control_height = old_height;
            });
        });
        ui.space(spacing::XXL);
        if app.detail_tracks.is_empty() {
            let (title, subtitle) = if app.detail_loading {
                (
                    "Caricamento brani…",
                    "La prima pagina apparirà appena pronta.",
                )
            } else {
                (
                    "Nessun brano",
                    "Questa playlist non contiene brani disponibili.",
                )
            };
            widgets::empty_state(ui, title, subtitle, app.dark);
        } else {
            self.draw_tracks(ui, &app.detail_tracks, usize::MAX, app);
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

    fn draw_lyrics(&mut self, ui: &mut Ui, app: &App) {
        widgets::page_title(ui, "Testo", None, app.dark);
        if let Some(track) = app.now.as_ref() {
            ui.styled_text(
                &format!("{} · {}", track.title, track.artist),
                TextStyle::new(typography::SUBTITLE),
                colors::secondary(app.dark),
            );
        }
        ui.space(spacing::XL);
        if app.lyrics.is_empty() {
            widgets::empty_state(
                ui,
                "Testo non disponibile",
                "Per questo brano non è stato trovato un testo sincronizzato.",
                app.dark,
            );
        } else {
            for line in &app.lyrics {
                let position = app.position_ms as f64 / 1000.0;
                let active = line.begin <= position + 0.05
                    && line.end.map(|end| end >= position).unwrap_or(true);
                ui.styled_text(
                    &line.text,
                    TextStyle::new(if active { 24.0 } else { 19.0 })
                        .weight(if active {
                            Weight::Semibold
                        } else {
                            Weight::Regular
                        })
                        .wrap(ui.available_width()),
                    if active {
                        colors::SYSTEM_BLUE
                    } else {
                        colors::secondary(app.dark)
                    },
                );
                ui.space(spacing::MD);
            }
        }
    }

    fn draw_settings(&mut self, ui: &mut Ui, app: &App) {
        let config = app.services.config.lock().clone();
        widgets::page_title(
            ui,
            "Impostazioni",
            Some("Audio, connessione, Automix e libreria locale."),
            app.dark,
        );

        section(ui, "Aspetto e riproduzione", |ui| {
            let mut dark = app.dark;
            if ui.toggle(&mut dark, "Aspetto scuro").changed() {
                self.send(Message::ToggleTheme);
            }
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
            if ui
                .add(Button::new("Salva impostazioni").icon(Icon::Check))
                .clicked()
            {
                self.send(Message::SaveConfig);
            }
            if ui.button("Aggiorna dispositivi").clicked() {
                self.send(Message::LoadDevices);
            }
            if ui.button("Account").clicked() {
                self.send(Message::Navigate(Screen::Account));
            }
        });
        ui.space(spacing::SM);
        ui.secondary(&format!("Ripetizione: {:?}", app.repeat));
        if ui.button("Cambia ripetizione").clicked() {
            self.send(Message::CycleRepeat);
        }
        if app.repeat == Repeat::Off {
            ui.caption("Ripetizione disattivata");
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
            ui.styled_text(
                &track.artist,
                TextStyle::new(typography::SUBTITLE),
                colors::secondary(app.dark),
            );
            if let Some(tier) = track.tier().badge() {
                ui.caption(tier);
            }
            ui.space(spacing::XL);
            let duration = app.duration_ms().unwrap_or(1).max(1) as f32;
            let mut position = app.position_ms() as f32;
            let scrubber = ui.add(
                Slider::new(&mut position, 0.0..=duration)
                    .width(ui.available_width().min(560.0))
                    .tint(colors::SYSTEM_BLUE),
            );
            if scrubber.changed() {
                self.seeking = true;
                self.send(Message::ScrubberMoved(position));
            } else if self.seeking && !scrubber.held {
                self.seeking = false;
                self.send(Message::SeekReleased);
            }
            ui.horizontal_centered(|ui| {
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
            });
            ui.space(spacing::LG);
            if ui
                .add(Button::new("Mostra testo").icon(Icon::Music))
                .clicked()
            {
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
                    let image = self.artwork(album.artwork.as_ref());
                    if widgets::album_card(ui, &album.title, &album.artist, image, app_dark(ui))
                        .clicked()
                    {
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
                    let image = self.artwork(playlist.artwork.as_ref());
                    let subtitle = playlist.description.as_deref().unwrap_or("Playlist");
                    if widgets::album_card(
                        ui,
                        &playlist.name,
                        &widgets::fitted(subtitle, 120.0, 14.0),
                        image,
                        app_dark(ui),
                    )
                    .clicked()
                    {
                        self.send(Message::OpenPlaylist(playlist.id.0.clone()));
                    }
                }
            });
            ui.space(spacing::XL);
        }
    }

    fn draw_tracks(&mut self, ui: &mut Ui, tracks: &[am_core::Track], limit: usize, app: &App) {
        let count = tracks.len().min(limit);
        for (index, track) in tracks.iter().take(count).enumerate() {
            let active = app
                .now
                .as_ref()
                .is_some_and(|current| current.id == track.id);
            let image = self.artwork(track.artwork.as_ref());
            let subtitle = format!("{} · {}", track.artist, track.album);
            let meta = track
                .tier()
                .badge()
                .map(str::to_string)
                .unwrap_or_else(|| am_platform::format_duration(track.duration_ms));
            let response =
                widgets::track_row(ui, &track.title, &subtitle, &meta, image, active, app.dark);
            self.request_visible_artwork(
                response.rect.intersects(&ui.clip),
                track.artwork.as_ref(),
            );
            if response.clicked() {
                self.send(Message::PlayTracks {
                    tracks: tracks.iter().take(count).cloned().collect(),
                    start: index,
                });
            }
            if index + 1 < count {
                widgets::divider(ui);
            }
        }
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
    fn window_created(&mut self, _window: &rust_glass::winit::window::Window) {
        tracing::info!("native window created");
    }

    fn close_requested(&mut self, _ctx: &mut Context) -> bool {
        tracing::info!("native window close requested");
        true
    }

    fn setup(&mut self, ctx: &mut Context) {
        tracing::info!("glass app setup");
        *self.waker.lock() = ctx.waker();
        ctx.theme.accent = colors::SYSTEM_BLUE;
        ctx.theme.title_size = typography::TITLE_LARGE;
        ctx.theme.body_size = typography::BODY;
        ctx.theme.caption_size = typography::META;
        ctx.theme.control_height = 44.0;
        ctx.theme.spacing = spacing::MD;
        ctx.theme.glass_tint = 0.35;
        self.make_ambient(ctx);
    }

    fn update(&mut self, ctx: &mut Context, _: &FrameInfo) {
        self.upload_artwork(ctx);
        self.text_editing = false;
        let shared = self.app.clone();
        let app = shared.lock();
        self.sync_nav(&app.screen);
        let width = ctx.screen.width();
        let height = ctx.screen.height();
        let metrics = Metrics::new(width, height);
        ctx.theme.dark = app.dark;
        ctx.theme.accent = colors::SYSTEM_BLUE;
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
        region(
            ctx,
            "page-content",
            rect(metrics.content_x, 0.0, metrics.content_width, height),
            |ui| {
                let content_width = ui.available_width().min(1280.0);
                ScrollArea::new()
                    .id("apple-music-page")
                    .content_width(content_width)
                    .insets(
                        spacing::XL,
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

        if metrics.sidebar {
            self.draw_sidebar(ctx, &app, height);
        } else if !full_player {
            self.draw_compact_tabs(ctx, metrics);
        }
        if !full_player {
            self.draw_account_fab(ctx, &app);
            self.draw_player(ctx, &app, metrics);
        }
        self.handle_keyboard(ctx);
    }
}

use rust_glass::App as AppTrait;

pub fn run(services: Arc<Services>) -> Result<(), String> {
    let (app, initial_task) = App::new(services);
    let shared_app = Arc::new(Mutex::new(app));
    let (input, receiver) = tokio::sync::mpsc::unbounded_channel();
    let waker = Arc::new(Mutex::new(None));
    let pending_artwork = Arc::new(Mutex::new(Vec::new()));
    let initial_task = Task::batch([initial_task, Task::done(Message::LoadPlaylists)]);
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
        size: (1440.0, 900.0),
        min_size: (390.0, 600.0),
        ..Options::default()
    };
    tracing::info!("starting native event loop");
    let result = rust_glass::run(
        options,
        GlassApp {
            app: shared_app,
            input,
            waker,
            pending_artwork,
            images: HashMap::new(),
            artwork_requested: HashSet::new(),
            ambient: None,
            seeking: false,
            nav_index: 0,
            library_tab: 0,
            text_editing: false,
        },
    );
    tracing::info!(?result, "native event loop returned");
    let _ = shutdown.send(());
    dispatcher
        .join()
        .map_err(|_| "dispatcher asincrono interrotto".to_string())?;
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
            images: HashMap::new(),
            artwork_requested: HashSet::new(),
            ambient: None,
            seeking: false,
            nav_index: 0,
            library_tab: 0,
            text_editing: false,
        }
    }

    fn render(app: &mut GlassApp, width: u32, height: u32, name: &str) {
        let mut headless = Headless::new(width, height, 1.0).expect("GPU headless renderer");
        app.setup(&mut headless.ctx);
        app.images.clear();
        let cover = headless.ctx.add_image(256, 256, cover_pixels());
        app.images.insert("preview://cover/512/512".into(), cover);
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
        services.engine.shutdown();
    }
}
