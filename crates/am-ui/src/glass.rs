use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use rust_glass::prelude::*;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use tokio::sync::oneshot;

use crate::{App, Message, Repeat, Screen, Services, Task};
use rust_glass::Waker;

const ACTION_BLUE: Color = Color::hex(0x0066CC);
const SKY_LINK_BLUE: Color = Color::hex(0x2997FF);
const PARCHMENT: Color = Color::hex(0xF5F5F7);
const TILE_DARK: Color = Color::hex(0x272729);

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
                dispatch_message(
                    &app,
                    &input,
                    &waker,
                    &pending_artwork,
                    Message::Tick,
                );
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
    seeking: bool,
}

impl GlassApp {
    fn send(&self, message: Message) {
        let _ = self.input.send(message);
    }

    fn artwork(&self, artwork: Option<&am_core::Artwork>) -> Option<ImageId> {
        let key = artwork?.sized(512);
        self.images.get(&key).copied()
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

    fn draw_global_nav(&self, ctx: &mut Context, app: &App) {
        let width = ctx.screen.width();
        let screen = &app.screen;
        let top = rect(0.0, 0.0, width, 44.0);
        ctx.background()
            .fill(top, Corner::Radius(0.0), Color::BLACK);
        region(ctx, "global-nav", top, |ui| {
            ui.surface = Surface::Content { dark: true };
            ui.spacing = 12.0;
            ui.horizontal(|ui| {
                ui.strong("Music");
                ui.space(16.0);
                let destinations = if width <= 640.0 {
                    vec![
                        ("Home", Screen::Home),
                        ("Cerca", Screen::Search),
                        ("Libreria", Screen::Library),
                    ]
                } else {
                    vec![
                        ("Home", Screen::Home),
                        ("Ascolta", Screen::Browse),
                        ("Cerca", Screen::Search),
                        ("Libreria", Screen::Library),
                    ]
                };
                for (label, destination) in destinations {
                    let response = ui.add(Button::new(label).plain().tinted(SKY_LINK_BLUE));
                    if response.clicked() {
                        self.send(Message::Navigate(destination));
                    }
                }
                if width > 760.0 {
                    ui.space(12.0);
                    if ui
                        .add(Button::new("Coda").plain().tinted(SKY_LINK_BLUE))
                        .clicked()
                    {
                        self.send(Message::Navigate(Screen::Queue));
                    }
                    if ui
                        .add(Button::new("Impostazioni").plain().tinted(SKY_LINK_BLUE))
                        .clicked()
                    {
                        self.send(Message::Navigate(Screen::Settings));
                    }
                } else if ui
                    .add(Button::new("Altro").plain().tinted(SKY_LINK_BLUE))
                    .clicked()
                {
                    self.send(Message::Navigate(Screen::Settings));
                }
            });
        });

        let title = section_title(screen);
        Panel::new("sub-nav", rect(0.0, 44.0, width, 52.0))
            .corner(Corner::Radius(0.0))
            .material(Material::REGULAR)
            .padding(8.0)
            .show(ctx, |ui| {
                ui.spacing = 14.0;
                ui.horizontal(|ui| {
                    ui.strong(title);
                    ui.space(12.0);
                    if matches!(screen, Screen::Album(_) | Screen::Playlist(_))
                        && ui.prominent_button("Riproduci").clicked()
                    {
                        if let Some(track) = app.detail_tracks.first() {
                            self.send(Message::PlayTrack(Box::new(track.clone())));
                        }
                    }
                    if ui
                        .add(Button::new("Account").plain().tinted(ACTION_BLUE))
                        .clicked()
                    {
                        self.send(Message::Navigate(Screen::Account));
                    }
                    if width > 640.0
                        && ui
                            .add(Button::new("Impostazioni").plain().tinted(ACTION_BLUE))
                            .clicked()
                    {
                        self.send(Message::Navigate(Screen::Settings));
                    }
                    if width <= 640.0
                        && ui
                            .add(Button::new("Coda").plain().tinted(ACTION_BLUE))
                            .clicked()
                    {
                        self.send(Message::Navigate(Screen::Queue));
                    }
                });
            });
    }

    fn draw_player(&mut self, ctx: &mut Context, app: &App) {
        let width = ctx.screen.width();
        let compact = width <= 640.0;
        let y = (ctx.screen.height() - 84.0).max(96.0);
        Panel::new("player-bar", rect(12.0, y, (width - 24.0).max(0.0), 72.0))
            .corner(Corner::Radius(18.0))
            .material(Material::REGULAR)
            .padding(10.0)
            .show(ctx, |ui| {
                ui.spacing = 10.0;
                ui.horizontal(|ui| {
                    if let Some(track) = app.now.as_ref() {
                        self.draw_art(ui, track.artwork.as_ref(), 48.0);
                        ui.vertical(if compact { 125.0 } else { 240.0 }, |ui| {
                            ui.strong(&track.title);
                            ui.secondary(&track.artist);
                        });
                    } else {
                        ui.vertical(200.0, |ui| {
                            ui.strong("Apple Music");
                            ui.secondary("Scegli un brano per iniziare");
                        });
                    }

                    if ui
                        .add(Button::new("‹‹").plain().tinted(ACTION_BLUE))
                        .clicked()
                    {
                        self.send(Message::Previous);
                    }
                    let playing = app.transport == am_audio::Transport::Playing;
                    if ui
                        .prominent_button(if playing { "Pausa" } else { "Play" })
                        .clicked()
                    {
                        self.send(Message::TogglePlay);
                    }
                    if ui
                        .add(Button::new("››").plain().tinted(ACTION_BLUE))
                        .clicked()
                    {
                        self.send(Message::Next);
                    }
                    if !compact {
                        if ui
                            .add(Button::new("Testo").plain().tinted(ACTION_BLUE))
                            .clicked()
                        {
                            self.send(Message::Navigate(Screen::Lyrics));
                            if let Some(track) = app.now.as_ref() {
                                self.send(Message::LoadLyrics(track.id.0.clone()));
                            }
                        }
                    }
                    if width > 760.0 {
                        if ui
                            .add(Button::new("Coda").plain().tinted(ACTION_BLUE))
                            .clicked()
                        {
                            self.send(Message::Navigate(Screen::Queue));
                        }
                    }
                    if width > 1180.0 {
                        if ui
                            .add(
                                Button::new(if app.shuffle { "Shuffle on" } else { "Shuffle" })
                                    .plain()
                                    .tinted(ACTION_BLUE),
                            )
                            .clicked()
                        {
                            self.send(Message::ToggleShuffle);
                        }
                        let repeat_label = format!("Repeat {:?}", app.repeat);
                        if ui
                            .add(Button::new(&repeat_label).plain().tinted(ACTION_BLUE))
                            .clicked()
                        {
                            self.send(Message::CycleRepeat);
                        }
                        if ui
                            .add(
                                Button::new(if app.automix { "Automix on" } else { "Automix" })
                                    .plain()
                                    .tinted(ACTION_BLUE),
                            )
                            .clicked()
                        {
                            self.send(Message::ToggleAutomix);
                        }
                        let mut volume = app.volume;
                        if ui.slider(&mut volume, 0.0..=1.0).changed() {
                            self.send(Message::SetVolume(volume));
                        }
                    }
                    if !compact
                        && ui
                            .add(Button::new("Espandi").plain().tinted(ACTION_BLUE))
                            .clicked()
                    {
                        self.send(Message::Navigate(Screen::FullPlayer));
                    }

                    if width > 760.0 {
                        let duration = app.duration_ms().unwrap_or(1).max(1) as f32;
                        let mut position = app.position_ms() as f32;
                        let scrubber = ui.slider(&mut position, 0.0..=duration);
                        if scrubber.changed() {
                            self.seeking = true;
                            self.send(Message::ScrubberMoved(position));
                        } else if self.seeking && !scrubber.held {
                            self.seeking = false;
                            self.send(Message::SeekReleased);
                        }
                    }
                });
            });
    }

    fn draw_art(&self, ui: &mut Ui, artwork: Option<&am_core::Artwork>, size: f32) {
        if let Some(id) = self.artwork(artwork) {
            ui.image(id, vec2(size, size), 8.0);
        } else {
            let area = ui.allocate(vec2(size, size));
            ui.painter()
                .fill(area, Corner::Radius(8.0), Color::hex(0xE7E7EA));
        }
    }

    fn draw_page(&mut self, ui: &mut Ui, app: &App) {
        match &app.screen {
            Screen::Home => self.draw_home(ui, app),
            Screen::Browse => self.draw_browse(ui, app),
            Screen::Search => self.draw_search(ui, app),
            Screen::Library => self.draw_library(ui, app),
            Screen::Album(_) | Screen::Playlist(_) | Screen::Artist(_) => self.draw_detail(ui, app),
            Screen::Queue => self.draw_queue(ui, app),
            Screen::Lyrics => self.draw_lyrics(ui, app),
            Screen::Settings => self.draw_settings(ui, app),
            Screen::Devices => self.draw_devices(ui, app),
            Screen::Diagnostics => self.draw_diagnostics(ui, app),
            Screen::Account => self.draw_account(ui, app),
            Screen::FullPlayer => self.draw_full_player(ui, app),
        }
        if let Some(error) = app.error.as_deref() {
            ui.space(20.0);
            ui.card(|ui| {
                ui.strong("Si è verificato un problema");
                ui.label(error);
                if ui.button("Chiudi").clicked() {
                    self.send(Message::DismissStatus);
                }
            });
        } else if let Some(status) = app.status.as_deref() {
            ui.space(16.0);
            ui.secondary(status);
        }
    }

    fn dark_tile(
        &self,
        ui: &mut Ui,
        id: &'static str,
        title: &str,
        subtitle: &str,
        action: &str,
        message: Message,
    ) {
        let area = ui.allocate(vec2(ui.available_width(), 228.0));
        ui.painter().fill(area, Corner::Radius(0.0), TILE_DARK);
        ui.in_rect(id, area.shrink(38.0), |tile| {
            tile.surface = Surface::Content { dark: true };
            tile.heading(title);
            tile.label(subtitle);
            tile.space(14.0);
            if tile.prominent_button(action).clicked() {
                self.send(message);
            }
        });
    }

    fn draw_home(&mut self, ui: &mut Ui, app: &App) {
        self.dark_tile(
            ui,
            "home-hero-content",
            "La musica, al centro.",
            "Ascolta la tua libreria e scopri nuove storie sonore.",
            "Esplora la musica",
            Message::Navigate(Screen::Browse),
        );
        ui.space(34.0);
        ui.heading("La tua libreria");
        ui.secondary(&format!(
            "{} brani · {} album",
            app.library.tracks.len(),
            app.library.albums.len()
        ));
        self.draw_albums(ui, &app.library.albums, 8);
        ui.space(28.0);
        ui.heading("Playlist");
        self.draw_playlists(ui, &app.playlists, 8);
        if !app.library.tracks.is_empty() {
            ui.space(28.0);
            ui.heading("Aggiunti di recente");
            self.draw_tracks(ui, &app.library.tracks, 8);
        }
    }

    fn draw_browse(&mut self, ui: &mut Ui, app: &App) {
        ui.heading("Scopri");
        ui.label("Album e playlist, con lo spazio per ascoltare davvero.");
        ui.space(20.0);
        self.dark_tile(
            ui,
            "browse-feature-content",
            "Un suono senza distrazioni.",
            "Trova il prossimo album da ascoltare dall’inizio alla fine.",
            "Cerca musica",
            Message::Navigate(Screen::Search),
        );
        ui.space(30.0);
        ui.heading("Album nella libreria");
        self.draw_albums(ui, &app.library.albums, 20);
        ui.space(26.0);
        ui.heading("Playlist");
        self.draw_playlists(ui, &app.playlists, 20);
    }

    fn draw_search(&mut self, ui: &mut Ui, app: &App) {
        ui.heading("Cerca musica");
        let mut query = app.search.clone();
        let mut changed = false;
        let mut submitted = false;
        ui.horizontal(|ui| {
            changed = ui
                .search_field(&mut query, "Brani, artisti, album")
                .changed();
            submitted = ui.prominent_button("Cerca").clicked();
        });
        if changed {
            self.send(Message::SearchChanged(query));
        }
        if submitted {
            self.send(Message::SearchSubmitted);
        }

        if let Some(results) = &app.results {
            ui.space(24.0);
            ui.heading("Brani");
            self.draw_tracks(ui, &results.tracks, 30);
            ui.space(24.0);
            ui.heading("Album");
            self.draw_albums(ui, &results.albums, 15);
            ui.space(24.0);
            ui.heading("Playlist");
            self.draw_playlists(ui, &results.playlists, 15);
        } else {
            ui.space(20.0);
            ui.secondary("I risultati appariranno qui.");
        }
    }

    fn draw_library(&mut self, ui: &mut Ui, app: &App) {
        ui.heading("Libreria");
        ui.horizontal(|ui| {
            ui.secondary(&format!(
                "{} brani · {} album · {} artisti",
                app.library.tracks.len(),
                app.library.albums.len(),
                app.library.artists.len()
            ));
            if ui
                .add(Button::new("Aggiorna").plain().tinted(ACTION_BLUE))
                .clicked()
            {
                self.send(Message::RefreshLibrary);
            }
        });
        ui.space(22.0);
        ui.heading("Album");
        self.draw_albums(ui, &app.library.albums, usize::MAX);
        ui.space(24.0);
        ui.heading("Brani");
        self.draw_tracks(ui, &app.library.tracks, usize::MAX);
    }

    fn draw_detail(&mut self, ui: &mut Ui, app: &App) {
        ui.heading(if app.detail_title.is_empty() {
            "Dettagli"
        } else {
            &app.detail_title
        });
        ui.horizontal(|ui| {
            ui.secondary(&format!("{} brani", app.detail_tracks.len()));
            if ui.prominent_button("Riproduci tutto").clicked() {
                if let Some(track) = app.detail_tracks.first() {
                    self.send(Message::PlayTrack(Box::new(track.clone())));
                }
            }
        });
        ui.space(20.0);
        self.draw_tracks(ui, &app.detail_tracks, usize::MAX);
    }

    fn draw_queue(&mut self, ui: &mut Ui, app: &App) {
        ui.heading("In coda");
        ui.label("La prossima musica, senza interrompere l’ascolto.");
        ui.space(18.0);
        self.draw_tracks(ui, &app.queue, usize::MAX);
        if app.queue.is_empty() {
            ui.secondary("La coda è vuota.");
        }
    }

    fn draw_lyrics(&mut self, ui: &mut Ui, app: &App) {
        ui.heading("Testo");
        if let Some(track) = app.now.as_ref() {
            ui.secondary(&format!("{} · {}", track.title, track.artist));
        }
        ui.space(20.0);
        if app.lyrics.is_empty() {
            ui.secondary("Il testo non è disponibile per questo brano.");
        } else {
            for line in &app.lyrics {
                let position = app.position_ms as f64 / 1000.0;
                let active = line.begin <= position + 0.05
                    && line.end.map(|end| end >= position).unwrap_or(true);
                if active {
                    ui.strong(&line.text);
                } else {
                    ui.secondary(&line.text);
                }
                ui.space(6.0);
            }
        }
    }

    fn draw_settings(&mut self, ui: &mut Ui, app: &App) {
        let config = app.services.config.lock().clone();
        ui.heading("Impostazioni");
        ui.label("Audio, connessione, Automix e libreria locale.");
        ui.space(18.0);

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
        ui.secondary(
            "La cache in RAM evita di riscaricare i segmenti durante il seek e usa più memoria.",
        );
        ui.space(12.0);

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
            ui.secondary("Per il percorso bit-perfect, il volume deve essere al 100%.");
        }

        ui.space(12.0);
        ui.strong("Profilo Automix");
        ui.secondary(am_automix::profile_label(app.profile));
        ui.horizontal(|ui| {
            for profile in am_automix::all_profiles() {
                let label = format!("{profile:?}");
                if ui
                    .add(Button::new(&label).plain().tinted(ACTION_BLUE))
                    .clicked()
                {
                    self.send(Message::SetProfile(profile));
                }
            }
        });

        ui.space(20.0);
        ui.strong("Libreria locale");
        ui.secondary(&format!(
            "Estensioni: {}",
            config.library.extensions.join(", ")
        ));
        let mut folder = app.folder_input.clone();
        if ui
            .text_edit(&mut folder, "Percorso della cartella musicale")
            .changed()
        {
            self.send(Message::FolderChanged(folder));
        }
        ui.horizontal(|ui| {
            if ui.prominent_button("Importa cartella").clicked() {
                self.send(Message::ImportFolder);
            }
            if ui
                .add(Button::new("Scansiona").plain().tinted(ACTION_BLUE))
                .clicked()
            {
                self.send(Message::ScanLibrary);
            }
            if ui
                .add(Button::new("Aggiorna libreria").plain().tinted(ACTION_BLUE))
                .clicked()
            {
                self.send(Message::RefreshLibrary);
            }
        });
        for folder in &app.library.local_folders {
            ui.secondary(folder);
        }

        ui.space(12.0);
        ui.horizontal(|ui| {
            ui.secondary(&format!("Ripetizione: {:?}", app.repeat));
            if ui
                .add(Button::new("Cambia").plain().tinted(ACTION_BLUE))
                .clicked()
            {
                self.send(Message::CycleRepeat);
            }
            if ui
                .add(Button::new("Uscite audio").plain().tinted(ACTION_BLUE))
                .clicked()
            {
                self.send(Message::Navigate(Screen::Devices));
            }
            if ui
                .add(Button::new("Account").plain().tinted(ACTION_BLUE))
                .clicked()
            {
                self.send(Message::Navigate(Screen::Account));
            }
            if ui
                .add(
                    Button::new("Salva impostazioni")
                        .plain()
                        .tinted(ACTION_BLUE),
                )
                .clicked()
            {
                self.send(Message::SaveConfig);
            }
        });
        ui.horizontal(|ui| {
            if ui
                .add(Button::new("Diagnostica").plain().tinted(ACTION_BLUE))
                .clicked()
            {
                self.send(Message::ToggleDiagnostics);
            }
            if ui
                .add(
                    Button::new("Aggiorna dispositivi")
                        .plain()
                        .tinted(ACTION_BLUE),
                )
                .clicked()
            {
                self.send(Message::LoadDevices);
            }
        });
        if app.repeat == Repeat::Off {
            ui.secondary("Ripetizione disattivata");
        }
    }

    fn draw_devices(&self, ui: &mut Ui, app: &App) {
        ui.heading("Uscita audio");
        ui.label("Scegli il dispositivo che riproduce la musica.");
        if ui
            .add(Button::new("Aggiorna").plain().tinted(ACTION_BLUE))
            .clicked()
        {
            self.send(Message::LoadDevices);
        }
        ui.space(18.0);
        if app.devices.is_empty() {
            ui.secondary("Ricerca dei dispositivi audio…");
        }
        for device in &app.devices {
            ui.card(|ui| {
                ui.horizontal(|ui| {
                    ui.vertical(360.0, |ui| {
                        ui.strong(&device.name);
                        ui.secondary(&format!("{} canali", device.max_channels));
                    });
                    if ui.prominent_button("Seleziona").clicked() {
                        self.send(Message::SelectDevice(device.key.clone()));
                    }
                });
            });
        }
    }

    fn draw_diagnostics(&self, ui: &mut Ui, app: &App) {
        ui.heading("Diagnostica audio");
        ui.label("Dettagli aggiornati dal motore di riproduzione.");
        ui.space(18.0);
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
        if ui
            .add(
                Button::new("Impostazioni audio")
                    .plain()
                    .tinted(ACTION_BLUE),
            )
            .clicked()
        {
            self.send(Message::Navigate(Screen::Settings));
        }
    }

    fn draw_account(&mut self, ui: &mut Ui, app: &App) {
        ui.heading("Account");
        if app.connected() {
            ui.label("Apple Music è collegato.");
            if let Some(note) = app.account_note.as_deref() {
                ui.secondary(note);
            }
            ui.horizontal(|ui| {
                if ui.prominent_button("Ricollega").clicked() {
                    self.send(Message::ConnectAccount);
                }
                if ui
                    .add(Button::new("Esci").plain().tinted(ACTION_BLUE))
                    .clicked()
                {
                    self.send(Message::DisconnectAccount);
                }
            });
        } else {
            ui.label("Accedi per cercare e ascoltare il catalogo Apple Music.");
            ui.space(12.0);
            let mut email = app.login_email.clone();
            if ui.text_edit(&mut email, "Email Apple ID").changed() {
                self.send(Message::LoginEmailChanged(email));
            }
            let mut password = app.login_password.clone();
            if ui
                .add(TextEdit::new(&mut password).hint("Password").password())
                .changed()
            {
                self.send(Message::LoginPasswordChanged(password));
            }
            if app.pending_2fa.is_some() {
                let mut code = app.login_code.clone();
                if ui.text_edit(&mut code, "Codice di verifica").changed() {
                    self.send(Message::LoginCodeChanged(code));
                }
                if ui.prominent_button("Verifica codice").clicked() {
                    self.send(Message::LoginCodeSubmit);
                }
            } else if ui.prominent_button("Accedi").clicked() {
                self.send(Message::LoginSubmit);
            }
            if app.account_busy {
                ui.spinner();
            }
            if let Some(note) = app.account_note.as_deref() {
                ui.secondary(note);
            }
        }
    }

    fn draw_full_player(&self, ui: &mut Ui, app: &App) {
        if let Some(track) = app.now.as_ref() {
            ui.align = Align::Center;
            if ui
                .add(Button::new("Indietro").plain().tinted(ACTION_BLUE))
                .clicked()
            {
                self.send(Message::Back);
            }
            self.draw_art(ui, track.artwork.as_ref(), 280.0);
            ui.space(20.0);
            ui.heading(&track.title);
            ui.secondary(&track.artist);
            ui.secondary(&track.album);
            if let Some(tier) = track.tier().badge() {
                ui.secondary(tier);
            }
            ui.space(20.0);
            ui.horizontal_centered(|ui| {
                if ui.button("Precedente").clicked() {
                    self.send(Message::Previous);
                }
                if ui.prominent_button("Play / Pausa").clicked() {
                    self.send(Message::TogglePlay);
                }
                if ui.button("Successivo").clicked() {
                    self.send(Message::Next);
                }
            });
        } else {
            ui.heading("In riproduzione");
            ui.secondary("Scegli un brano dalla libreria o dalla ricerca.");
        }
    }

    fn draw_albums(&self, ui: &mut Ui, albums: &[am_core::Album], limit: usize) {
        if albums.is_empty() {
            ui.secondary("Gli album appariranno qui.");
            return;
        }
        let columns = if ui.available_width() >= 1393.0 {
            5
        } else if ui.available_width() >= 1021.0 {
            4
        } else if ui.available_width() >= 787.0 {
            3
        } else if ui.available_width() >= 593.0 {
            2
        } else {
            1
        };
        for chunk in albums
            .iter()
            .take(limit)
            .collect::<Vec<_>>()
            .chunks(columns)
        {
            ui.grid(columns, 20.0, |ui, column| {
                if let Some(album) = chunk.get(column) {
                    ui.card(|ui| {
                        self.draw_art(ui, album.artwork.as_ref(), 150.0);
                        ui.strong(&album.title);
                        ui.secondary(&album.artist);
                        if ui
                            .add(Button::new("Apri").plain().tinted(ACTION_BLUE))
                            .clicked()
                        {
                            self.send(Message::OpenAlbum(album.id.0.clone()));
                        }
                    });
                }
            });
        }
    }

    fn draw_playlists(&self, ui: &mut Ui, playlists: &[am_core::Playlist], limit: usize) {
        if playlists.is_empty() {
            ui.secondary("Nessuna playlist disponibile.");
            return;
        }
        for playlist in playlists.iter().take(limit) {
            ui.card(|ui| {
                ui.horizontal(|ui| {
                    self.draw_art(ui, playlist.artwork.as_ref(), 52.0);
                    ui.vertical(220.0, |ui| {
                        ui.strong(&playlist.name);
                        ui.secondary(playlist.description.as_deref().unwrap_or("Playlist"));
                    });
                    if ui
                        .add(Button::new("Apri").plain().tinted(ACTION_BLUE))
                        .clicked()
                    {
                        self.send(Message::OpenPlaylist(playlist.id.0.clone()));
                    }
                });
            });
        }
    }

    fn draw_tracks(&self, ui: &mut Ui, tracks: &[am_core::Track], limit: usize) {
        if tracks.is_empty() {
            ui.secondary("Nessun brano disponibile.");
            return;
        }
        for (index, track) in tracks.iter().take(limit).enumerate() {
            ui.horizontal(|ui| {
                self.draw_art(ui, track.artwork.as_ref(), 44.0);
                ui.vertical(260.0, |ui| {
                    ui.strong(&track.title);
                    ui.secondary(&format!("{} · {}", track.artist, track.album));
                    ui.caption(&am_platform::format_duration(track.duration_ms));
                    if let Some(tier) = track.tier().badge() {
                        ui.caption(tier);
                    }
                });
                if ui
                    .add(Button::new("Play").plain().tinted(ACTION_BLUE))
                    .clicked()
                {
                    self.send(Message::PlayTrack(Box::new(track.clone())));
                }
                if index + 1 < tracks.len().min(limit) {
                    ui.separator();
                }
            });
        }
    }
}

impl AppTrait for GlassApp {
    fn setup(&mut self, ctx: &mut Context) {
        *self.waker.lock() = ctx.waker();
        ctx.theme.accent = ACTION_BLUE;
        ctx.theme.title_size = 40.0;
        ctx.theme.body_size = 17.0;
        ctx.theme.caption_size = 14.0;
        ctx.theme.control_height = 44.0;
        ctx.theme.spacing = 12.0;
    }

    fn update(&mut self, ctx: &mut Context, _: &FrameInfo) {
        let keys = ctx
            .input
            .keys
            .iter()
            .filter_map(|(key, _)| match key {
                rust_glass::input::Key::Space => Some("space".to_string()),
                rust_glass::input::Key::Escape => Some("escape".to_string()),
                rust_glass::input::Key::Left => Some("left".to_string()),
                rust_glass::input::Key::Right => Some("right".to_string()),
                rust_glass::input::Key::Char(character) => Some(character.to_string()),
                _ => None,
            })
            .collect::<Vec<_>>();
        if !keys.is_empty() {
            self.send(Message::KeysPressed(keys));
        }

        self.upload_artwork(ctx);
        let shared = self.app.clone();
        let app = shared.lock();
        let width = ctx.screen.width();
        let height = ctx.screen.height();
        ctx.theme.dark = app.dark;
        ctx.theme.accent = ACTION_BLUE;
        ctx.theme.title_size = if width <= 419.0 {
            28.0
        } else if width <= 640.0 {
            34.0
        } else {
            40.0
        };
        ctx.theme.body_size = 17.0;
        ctx.theme.caption_size = 14.0;
        ctx.theme.control_height = 44.0;
        ctx.clear_color = if app.dark {
            Color::hex(0x1D1D1F)
        } else {
            PARCHMENT
        };

        self.draw_global_nav(ctx, &app);
        let full_player = matches!(app.screen, Screen::FullPlayer);
        let content_height = (height - if full_player { 104.0 } else { 188.0 }).max(120.0);
        region(
            ctx,
            "page-content",
            rect(24.0, 104.0, (width - 48.0).max(0.0), content_height),
            |ui| {
                let content_width = ui.available_width().min(1440.0);
                ScrollArea::new()
                    .id("apple-music-page")
                    .content_width(content_width)
                    .show(ui, |ui| self.draw_page(ui, &app));
            },
        );
        if !full_player {
            self.draw_player(ctx, &app);
        }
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
        size: (1360.0, 860.0),
        min_size: (400.0, 520.0),
        ..Options::default()
    };
    let result = rust_glass::run(
        options,
        GlassApp {
            app: shared_app,
            input,
            waker,
            pending_artwork,
            images: HashMap::new(),
            seeking: false,
        },
    );
    let _ = shutdown.send(());
    dispatcher
        .join()
        .map_err(|_| "dispatcher asincrono interrotto".to_string())?;
    result
}

fn section_title(screen: &Screen) -> &'static str {
    match screen {
        Screen::Home => "Home",
        Screen::Browse => "Ascolta",
        Screen::Search => "Cerca",
        Screen::Library => "Libreria",
        Screen::Album(_) => "Album",
        Screen::Artist(_) => "Artista",
        Screen::Playlist(_) => "Playlist",
        Screen::Queue => "In coda",
        Screen::Lyrics => "Testo",
        Screen::Settings => "Impostazioni",
        Screen::Devices => "Uscita audio",
        Screen::Diagnostics => "Diagnostica",
        Screen::Account => "Account",
        Screen::FullPlayer => "In riproduzione",
    }
}
