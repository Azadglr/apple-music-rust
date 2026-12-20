//! The library and playlist pages reached from the sidebar, and the menu of a
//! track row.

use rust_glass::prelude::*;

use super::GlassApp;
use crate::local_editor::EditorMessage;
use crate::playlist_edit::PlaylistEdit;
use crate::theme::{spacing, Metrics};
use crate::widgets;
use crate::{App, Message, Screen};

impl GlassApp {
    pub(super) fn draw_recently_added(&mut self, ui: &mut Ui, app: &App) {
        widgets::page_title(ui, "Aggiunti di recente", None, app.dark);
        self.track_page(ui, app, &app.recently_added, "Nessun brano importato");
    }

    pub(super) fn draw_favourites(&mut self, ui: &mut Ui, app: &App) {
        widgets::page_title(ui, "Preferiti", None, app.dark);
        self.track_page(ui, app, &app.favourites, "Nessun preferito");
    }

    pub(super) fn draw_history(&mut self, ui: &mut Ui, app: &App) {
        widgets::page_title(ui, "Cronologia", None, app.dark);
        self.track_page(ui, app, &app.played, "Non hai ancora ascoltato nulla");
    }

    pub(super) fn draw_songs(&mut self, ui: &mut Ui, app: &App) {
        widgets::page_title(ui, "Brani", None, app.dark);
        if ui
            .add(Button::new("Aggiungi brano").icon(Icon::Plus))
            .clicked()
        {
            self.send(Message::Navigate(Screen::ImportTrack));
        }
        ui.space(spacing::LG);
        self.track_page(ui, app, &app.library.tracks, "Nessun brano nella libreria");
    }

    fn track_page(&mut self, ui: &mut Ui, app: &App, tracks: &[am_core::Track], empty: &str) {
        if tracks.is_empty() {
            widgets::empty_state(
                ui,
                empty,
                "Ascolta, aggiungi ai preferiti o importa musica per riempire questa pagina.",
                app.dark,
            );
        } else {
            self.draw_tracks(ui, tracks, usize::MAX, app);
        }
    }

    pub(super) fn draw_album_page(&mut self, ui: &mut Ui, app: &App, metrics: Metrics) {
        widgets::page_title(ui, "Album", None, app.dark);
        if app.library.albums.is_empty() {
            widgets::empty_state(
                ui,
                "Nessun album",
                "Importa la tua musica dalle impostazioni.",
                app.dark,
            );
        } else {
            self.draw_albums(ui, &app.library.albums, usize::MAX, metrics);
        }
    }

    pub(super) fn draw_artists(&mut self, ui: &mut Ui, app: &App) {
        widgets::page_title(ui, "Artisti", None, app.dark);
        if app.library.artists.is_empty() {
            widgets::empty_state(
                ui,
                "Nessun artista",
                "Importa la tua musica dalle impostazioni.",
                app.dark,
            );
        }
        for artist in &app.library.artists {
            if widgets::plain_button(ui, &artist.name, Icon::User).clicked() {
                self.send(Message::OpenArtist(artist.name.clone()));
            }
            widgets::divider(ui);
        }
    }

    pub(super) fn draw_new_playlist(&mut self, ui: &mut Ui, app: &App) {
        widgets::page_title(
            ui,
            "Crea playlist",
            Some("Aggiungi poi i brani dal menu con il tasto destro."),
            app.dark,
        );
        let mut name = app.playlist_name.clone();
        let width = ui.available_width().min(420.0);
        let field = ui.add(
            TextEdit::new(&mut name)
                .hint("Nome della playlist")
                .width(width),
        );
        self.text_editing |= field.focused;
        if field.changed() {
            self.send(Message::PlaylistNameChanged(name.clone()));
        }
        let submitted = field.focused && ui.ctx.input.take_key(rust_glass::input::Key::Enter);
        ui.space(spacing::LG);
        ui.add_enabled(!name.trim().is_empty(), |ui| {
            if ui.add(Button::new("Crea").icon(Icon::Plus)).clicked() || submitted {
                self.send(Message::CreatePlaylist);
            }
        });
    }

    /// The Liquid Glass menu opened with the secondary button on a track.
    pub(super) fn track_menu(
        &mut self,
        ui: &mut Ui,
        target: &Response,
        track: &am_core::Track,
        app: &App,
    ) {
        let menu = target.id.with("ctx");
        // The menu has two faces: the actions, and the choice of a playlist.
        let choosing = menu.with("playlists");
        let front = menu.with("front");
        if target.secondary_clicked {
            ui.ctx.set(choosing, false);
            ui.ctx.set(front, false);
        }
        context_menu(ui.ctx, target, 340.0, |ui| {
            if ui.ctx.get::<bool>(choosing) {
                self.playlist_choices(ui, menu, choosing, front, track, app);
                return;
            }
            let local_row = am_catalog::local_row(&track.id.0);
            if ui
                .add(MenuItem::new("Riproduci ora").icon(Icon::Play))
                .clicked()
            {
                self.send(Message::PlayTrack(Box::new(track.clone())));
                ui.ctx.set_popup(menu, false);
            }
            if let Some(row) = local_row {
                if ui
                    .add(MenuItem::new("Modifica informazioni").icon(Icon::Gear))
                    .clicked()
                {
                    self.send(Message::Editor(EditorMessage::Edit(row)));
                    ui.ctx.set_popup(menu, false);
                }
            }
            let favourite = app.favourite_ids.contains(&track.id.0);
            let label = if favourite {
                "Rimuovi dai preferiti"
            } else {
                "Aggiungi ai preferiti"
            };
            if ui.add(MenuItem::new(label).icon(Icon::Heart)).clicked() {
                self.send(Message::ToggleFavourite(Box::new(track.clone())));
                ui.ctx.set_popup(menu, false);
            }
            if ui
                .add(MenuItem::new("Vai all’artista").icon(Icon::User))
                .clicked()
            {
                self.send(Message::OpenTrackArtist {
                    id: track.id.0.clone(),
                    name: track.artist.clone(),
                });
                ui.ctx.set_popup(menu, false);
            }
            let album = track.album_id.clone().map(|id| id.0).or_else(|| {
                (local_row.is_some() && !track.album.is_empty())
                    .then(|| format!("local:{}", track.album))
            });
            if let Some(album) = album {
                if ui
                    .add(MenuItem::new("Vai all’album").icon(Icon::Music))
                    .clicked()
                {
                    self.send(Message::OpenAlbum(album));
                    ui.ctx.set_popup(menu, false);
                }
            }
            if ui
                .add(
                    MenuItem::new("Aggiungi come ultimo alla coda").icon(Icon::Layers),
                )
                .clicked()
            {
                self.send(Message::QueueAdd(vec![track.clone()]));
                ui.ctx.set_popup(menu, false);
            }
            if ui
                .add(MenuItem::new("Aggiungi come primo alla coda").icon(Icon::ChevronUp))
                .clicked()
            {
                self.send(Message::QueueAddFirst(track.clone()));
                ui.ctx.set_popup(menu, false);
            }
            if ui
                .add(MenuItem::new("Aggiungi casualmente alla coda").icon(Icon::Flash))
                .clicked()
            {
                self.send(Message::QueueAddRandom(track.clone()));
                ui.ctx.set_popup(menu, false);
            }
            if ui
                .add(MenuItem::new("Aggiungi in fondo a playlist…").icon(Icon::Plus))
                .clicked()
            {
                ui.ctx.set(front, false);
                ui.ctx.set(choosing, true);
                ui.ctx.request_repaint();
            }
            if ui
                .add(MenuItem::new("Aggiungi in cima a playlist…").icon(Icon::ChevronUp))
                .clicked()
            {
                ui.ctx.set(front, true);
                ui.ctx.set(choosing, true);
                ui.ctx.request_repaint();
            }
            if let Some(playlist) = app.removable_from(track) {
                if ui
                    .add(MenuItem::new("Rimuovi dalla playlist").destructive())
                    .clicked()
                {
                    self.send(Message::PlaylistEdit(PlaylistEdit::Remove {
                        playlist: playlist.to_string(),
                        track: Box::new(track.clone()),
                    }));
                    ui.ctx.set_popup(menu, false);
                }
            }
            let upcoming = app
                .queue()
                .iter()
                .enumerate()
                .skip(app.queue_index() + 1)
                .any(|(_, queued)| queued.id == track.id);
            if upcoming {
                if ui
                    .add(MenuItem::new("Rimuovi dalla coda").icon(Icon::Close))
                    .clicked()
                {
                    self.send(Message::QueueRemove(track.id.0.clone()));
                    ui.ctx.set_popup(menu, false);
                }
            }
            // Le azioni distruttive restano insieme in fondo al menu.
            if local_row.is_some() || track.id.0.starts_with("i.") {
                if ui
                    .add(
                        MenuItem::new("Rimuovi dalla libreria")
                            .icon(Icon::Warning)
                            .destructive(),
                    )
                    .clicked()
                {
                    self.track_deletion = Some(super::TrackDeletion {
                        track: track.clone(),
                    });
                    self.playlist_deletion = None;
                    ui.ctx.set_popup(menu, false);
                }
            }
        });
    }

    /// Every playlist `track` can be added to: the ones kept here and, for a
    /// song of Apple Music, the account's.
    fn playlist_choices(
        &mut self,
        ui: &mut Ui,
        menu: Id,
        choosing: Id,
        front: Id,
        track: &am_core::Track,
        app: &App,
    ) {
        let prepend = ui.ctx.get::<bool>(front);
        if ui
            .add(MenuItem::new("Indietro").icon(Icon::ChevronLeft))
            .clicked()
        {
            ui.ctx.set(choosing, false);
            ui.ctx.set(front, false);
            ui.ctx.request_repaint();
        }
        // The account's playlists host every song: a track of this computer
        // joins one by being uploaded to the cloud library on the way in.
        let account: Vec<&am_core::Playlist> =
            app.playlists.iter().filter(|p| p.editable).collect();
        let rows = app.local_playlists.len() + account.len();
        // Past eight playlists the list scrolls, so the menu stays on screen.
        let height = rows.min(8) as f32 * 38.0;
        if rows > 0 {
            ScrollArea::new()
                .id("playlist-choices")
                .height(height)
                .show(ui, |ui| {
                    for playlist in &app.local_playlists {
                        let name = widgets::fitted(&playlist.name, 200.0, 17.0);
                        if ui.add(MenuItem::new(&name).icon(Icon::Layers)).clicked() {
                            self.send(Message::AddToPlaylist {
                                playlist: playlist.id,
                                track: Box::new(track.clone()),
                                front: prepend,
                            });
                            ui.ctx.set_popup(menu, false);
                        }
                    }
                    // A song of this computer is uploaded to the cloud
                    // library first: Apple's playlists take only the songs
                    // their library keeps. A song of Apple goes in directly.
                    let local = am_catalog::local_row(&track.id.0).is_some();
                    for playlist in account {
                        let name = widgets::fitted(&playlist.name, 200.0, 17.0);
                        if ui.add(MenuItem::new(&name).icon(Icon::Heart)).clicked() {
                            if local {
                                self.send(Message::UploadToCloudThenAdd {
                                    playlist: Some(playlist.id.0.clone()),
                                    track: Box::new(track.clone()),
                                    front: prepend,
                                });
                            } else {
                                self.send(Message::PlaylistEdit(PlaylistEdit::AddToAccount {
                                    playlist: playlist.id.0.clone(),
                                    track: Box::new(track.clone()),
                                    front: prepend,
                                }));
                            }
                            ui.ctx.set_popup(menu, false);
                        }
                    }
                });
        }
        if ui
            .add(MenuItem::new("Nuova playlist…").icon(Icon::Star))
            .clicked()
        {
            self.send(Message::Navigate(Screen::NewPlaylist));
            ui.ctx.set_popup(menu, false);
        }
    }
}
