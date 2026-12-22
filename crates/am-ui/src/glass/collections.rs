//! The library and playlist pages reached from the sidebar, and the menu of a
//! track row.

use rust_glass::prelude::*;

use super::GlassApp;
use crate::local_editor::EditorMessage;
use crate::playlist_edit::PlaylistEdit;
use crate::theme::{colors, spacing, Metrics};
use crate::track_menu::TrackMenuMessage;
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
    ///
    /// It has four faces: the actions, the choice of a playlist (with the
    /// place the song takes in it), the choice of where it joins the queue,
    /// and the choice of one of its artists.
    pub(super) fn track_menu(
        &mut self,
        ui: &mut Ui,
        target: &Response,
        track: &am_core::Track,
        app: &App,
    ) {
        let menu = target.id.with("ctx");
        let face_id = menu.with("face");
        let position = menu.with("position");
        if target.secondary_clicked {
            ui.ctx.set(face_id, 0u8);
            ui.ctx.set(position, 0u8);
            // The artists behind the names are needed by "Mostra autore".
            if !am_catalog::is_local(&track.id.0)
                && app.links_for(track).is_none()
                && self.links_requested.as_deref() != Some(track.id.0.as_str())
            {
                self.links_requested = Some(track.id.0.clone());
                self.send(Message::LoadTrackLinks(track.id.0.clone()));
            }
        }
        let limit = (ui.ctx.screen.height() - 90.0).max(240.0);
        context_menu(ui.ctx, target, 340.0, |ui| {
            let face = ui.ctx.get::<u8>(face_id);
            match face {
                1 => self.playlist_choices(ui, menu, face_id, position, track, app),
                2 => self.queue_choices(ui, menu, face_id, track),
                3 => self.author_choices(ui, menu, face_id, track, app),
                _ => ScrollArea::new()
                    .id("track-menu")
                    .max_height(limit.min(MAIN_MENU_HEIGHT))
                    .show(ui, |ui| self.track_actions(ui, menu, face_id, track, app)),
            }
        });
    }

    /// The first face of the menu of a track.
    fn track_actions(
        &mut self,
        ui: &mut Ui,
        menu: Id,
        face_id: Id,
        track: &am_core::Track,
        app: &App,
    ) {
        let local_row = am_catalog::local_row(&track.id.0);
        let apple = local_row.is_none();
        let library_song = track.id.0.starts_with("i.");
        let catalog_song = !track.id.0.is_empty() && track.id.0.bytes().all(|b| b.is_ascii_digit());
        let close = |ui: &mut Ui| ui.ctx.set_popup(menu, false);

        // Pin: shared with the account, so the other devices show it too.
        if library_song {
            let pinned = app.song_pinned(&track.id.0);
            let (label, icon) = if pinned {
                ("Rimuovi pin dal brano", Icon::Pin)
            } else {
                ("Pinna brano", Icon::Pin)
            };
            if ui.add(MenuItem::new(label).icon(icon)).clicked() {
                self.send(Message::TrackMenu(TrackMenuMessage::Pin {
                    id: track.id.0.clone(),
                    pin: !pinned,
                }));
                close(ui);
            }
        }
        if !am_catalog::is_local(&track.id.0) {
            if app.is_downloaded(&track.id.0) {
                if ui
                    .add(MenuItem::new("Rimuovi download").icon(Icon::Download))
                    .clicked()
                {
                    self.send(Message::RemoveDownload(track.id.0.clone()));
                    close(ui);
                }
            } else if app.download_pending(&track.id.0) {
                ui.add_enabled(false, |ui| {
                    ui.add(MenuItem::new("Scaricamento…").icon(Icon::Download));
                });
            } else if ui.add(MenuItem::new("Scarica").icon(Icon::Download)).clicked() {
                self.send(Message::DownloadTrack(Box::new(track.clone())));
                close(ui);
            }
        }
        if ui
            .add(
                MenuItem::new("Aggiungi a playlist")
                    .icon(Icon::Plus)
                    .shortcut(">"),
            )
            .clicked()
        {
            ui.ctx.set(face_id, 1u8);
            ui.ctx.request_repaint();
        }
        let current = app.now_playing().is_some_and(|now| now.id == track.id);
        if current {
            let playing = app.transport_state() == am_audio::Transport::Playing;
            let (label, icon) = if playing {
                ("Ferma", Icon::Pause)
            } else {
                ("Riproduci", Icon::Play)
            };
            if ui.add(MenuItem::new(label).icon(icon)).clicked() {
                // TogglePlay resume a paused current track instead of
                // restarting it from zero through PlayTrack.
                self.send(Message::TogglePlay);
                close(ui);
            }
        } else if ui
            .add(MenuItem::new("Riproduci").icon(Icon::Play))
            .clicked()
        {
            self.send(Message::PlayTrack(Box::new(track.clone())));
            close(ui);
        }
        if ui
            .add(
                MenuItem::new("Aggiungi alla coda")
                    .icon(Icon::Layers)
                    .shortcut(">"),
            )
            .clicked()
        {
            ui.ctx.set(face_id, 2u8);
            ui.ctx.request_repaint();
        }
        let upcoming = app
            .queue()
            .iter()
            .skip(app.queue_index() + 1)
            .any(|queued| queued.id == track.id);
        if upcoming
            && ui
                .add(MenuItem::new("Rimuovi dalla coda").icon(Icon::Close))
                .clicked()
        {
            self.send(Message::QueueRemove(track.id.0.clone()));
            close(ui);
        }
        if (catalog_song || local_row.is_some())
            && ui
                .add(MenuItem::new("Crea stazione").icon(Icon::Flash))
                .clicked()
        {
            self.send(Message::CreateStation(Box::new(track.clone())));
            close(ui);
        }
        let favourite = app.favourite_ids.contains(&track.id.0);
        let label = if favourite {
            "Rimuovi dai preferiti"
        } else {
            "Aggiungi ai preferiti"
        };
        if ui.add(MenuItem::new(label).icon(Icon::Heart)).clicked() {
            self.send(Message::ToggleFavourite(Box::new(track.clone())));
            close(ui);
        }
        if apple
            && ui
                .add(MenuItem::new("Suggerisci meno").icon(Icon::Minus))
                .clicked()
        {
            self.send(Message::TrackMenu(TrackMenuMessage::SuggestLess(Box::new(
                track.clone(),
            ))));
            close(ui);
        }
        if let Some(row) = local_row {
            if ui
                .add(MenuItem::new("Modifica tag del file").icon(Icon::Pencil))
                .clicked()
            {
                self.send(Message::Editor(EditorMessage::Edit(row)));
                close(ui);
            }
        }
        if ui
            .add(MenuItem::new("Proprietà…").icon(Icon::Info))
            .clicked()
        {
            self.properties = Some(super::properties::PropertiesWindow::new(track.clone()));
            self.send(Message::TrackMenu(TrackMenuMessage::Properties(Box::new(
                track.clone(),
            ))));
            close(ui);
        }
        // Mostra autore: with several artists the user picks one.
        let artists = app.links_for(track).map_or(0, |links| links.artists.len());
        if artists > 1 {
            if ui
                .add(
                    MenuItem::new("Mostra autore")
                        .icon(Icon::User)
                        .shortcut(">"),
                )
                .clicked()
            {
                ui.ctx.set(face_id, 3u8);
                ui.ctx.request_repaint();
            }
        } else if ui
            .add(MenuItem::new("Mostra autore").icon(Icon::User))
            .clicked()
        {
            self.send(Message::OpenTrackArtist {
                id: track.id.0.clone(),
                name: track.artist.clone(),
            });
            close(ui);
        }
        let album = track
            .album_id
            .clone()
            .map(|id| id.0)
            .or_else(|| app.links_for(track).and_then(|links| links.album.clone()))
            .or_else(|| {
                (local_row.is_some() && !track.album.is_empty())
                    .then(|| format!("local:{}", track.album))
            });
        if let Some(album) = album {
            if ui
                .add(MenuItem::new("Mostra album").icon(Icon::Music))
                .clicked()
            {
                self.send(Message::OpenAlbum(album));
                close(ui);
            }
        }
        if catalog_song {
            if ui
                .add(MenuItem::new("Condividi").icon(Icon::Share))
                .clicked()
            {
                let link = app
                    .links_for(track)
                    .and_then(|links| links.url.clone())
                    .unwrap_or_else(|| {
                        let storefront = app.services.storefront.lock().0.clone();
                        format!("https://music.apple.com/{storefront}/song/{}", track.id.0)
                    });
                ui.ctx.copy_text(link);
                ui.ctx
                    .toast(Some(Icon::Check), "Link del brano copiato negli appunti");
                close(ui);
            }
        }
        if let Some(playlist) = app.removable_from(track) {
            if ui
                .add(
                    MenuItem::new("Rimuovi dalla playlist")
                        .icon(Icon::Minus)
                        .destructive(),
                )
                .clicked()
            {
                self.send(Message::PlaylistEdit(PlaylistEdit::Remove {
                    playlist: playlist.to_string(),
                    track: Box::new(track.clone()),
                }));
                close(ui);
            }
        }
        // The destructive action stays last.
        if (local_row.is_some() || library_song)
            && ui
                .add(
                    MenuItem::new("Elimina dalla libreria")
                        .icon(Icon::Trash)
                        .destructive(),
                )
                .clicked()
        {
            self.track_deletion = Some(super::TrackDeletion {
                track: track.clone(),
            });
            self.playlist_deletion = None;
            close(ui);
        }
    }

    /// Where the song joins the queue.
    fn queue_choices(&mut self, ui: &mut Ui, menu: Id, face_id: Id, track: &am_core::Track) {
        back_item(ui, face_id);
        let close = |ui: &mut Ui| ui.ctx.set_popup(menu, false);
        if ui
            .add(MenuItem::new("Come ultimo").icon(Icon::ChevronDown))
            .clicked()
        {
            self.send(Message::QueueAdd(vec![track.clone()]));
            close(ui);
        }
        if ui
            .add(MenuItem::new("Come primo").icon(Icon::ChevronUp))
            .clicked()
        {
            self.send(Message::QueueAddFirst(track.clone()));
            close(ui);
        }
        if ui
            .add(MenuItem::new("Casualmente").icon(Icon::Flash))
            .clicked()
        {
            self.send(Message::QueueAddRandom(track.clone()));
            close(ui);
        }
    }

    /// The artists of a song, each with the round picture Apple has for them.
    fn author_choices(
        &mut self,
        ui: &mut Ui,
        menu: Id,
        face_id: Id,
        track: &am_core::Track,
        app: &App,
    ) {
        back_item(ui, face_id);
        let Some(links) = app.links_for(track) else {
            ui.secondary("Autori non disponibili");
            return;
        };
        for (index, (id, name)) in links.artists.iter().enumerate() {
            let picture = links
                .artist_pictures
                .get(index)
                .cloned()
                .flatten()
                .map(|url_template| am_core::Artwork {
                    url_template,
                    width: Some(ARTIST_PICTURE),
                    height: Some(ARTIST_PICTURE),
                });
            let response = ui.allocate_response(vec2(ui.available_width(), 44.0), Sense::Click);
            ui.ctx.focusable(response.id);
            if response.hovered {
                ui.ctx.cursor = rust_glass::context::Cursor::Pointer;
                ui.painter().fill(
                    response.rect.shrink(2.0),
                    Corner::Radius(10.0),
                    colors::grouped(app.dark),
                );
            }
            let circle =
                Rect::from_center_size(response.rect.min + vec2(26.0, 22.0), Vec2::splat(32.0));
            match self.large_artwork(picture.as_ref()) {
                Some(image) => ui.painter().image(
                    circle,
                    Corner::Capsule,
                    image,
                    rect(0.0, 0.0, 1.0, 1.0),
                    Color::WHITE,
                ),
                None => {
                    ui.painter()
                        .fill(circle, Corner::Capsule, colors::grouped(app.dark));
                    ui.painter().icon(
                        circle.center(),
                        14.0,
                        Icon::User,
                        colors::secondary(app.dark),
                    );
                }
            }
            let name = widgets::fitted(name, 230.0, 15.0);
            widgets::text(
                ui,
                response.rect.min + vec2(52.0, 13.0),
                &name,
                15.0,
                Weight::Regular,
                colors::label(app.dark),
            );
            if response.clicked() {
                self.send(Message::OpenArtistPage {
                    id: id.clone(),
                    name: links.artists[index].1.clone(),
                });
                ui.ctx.set_popup(menu, false);
            }
        }
    }

    /// Every playlist `track` can be added to, after the place it takes in
    /// them: the ones kept here and, for a song of Apple Music, the account's.
    fn playlist_choices(
        &mut self,
        ui: &mut Ui,
        menu: Id,
        face_id: Id,
        position_id: Id,
        track: &am_core::Track,
        app: &App,
    ) {
        back_item(ui, face_id);
        let mut position = ui.ctx.get::<u8>(position_id);
        for (index, (label, icon)) in [
            ("Per ultimo", Icon::ChevronDown),
            ("Per primo", Icon::ChevronUp),
            ("Casualmente", Icon::Flash),
        ]
        .into_iter()
        .enumerate()
        {
            if ui
                .add(
                    MenuItem::new(label)
                        .icon(icon)
                        .checked(position == index as u8),
                )
                .clicked()
            {
                position = index as u8;
                ui.ctx.set(position_id, position);
            }
        }
        ui.secondary("  nella playlist:");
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
                            self.send(if position == 2 {
                                Message::AddToPlaylistRandom {
                                    playlist: playlist.id,
                                    track: Box::new(track.clone()),
                                }
                            } else {
                                Message::AddToPlaylist {
                                    playlist: playlist.id,
                                    track: Box::new(track.clone()),
                                    front: position == 1,
                                }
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
                                // The upload flow keeps the requested position;
                                // random is resolved after Apple returns the
                                // library twin of the uploaded song.
                                self.send(Message::UploadToCloudThenAdd {
                                    playlist: Some(playlist.id.0.clone()),
                                    track: Box::new(track.clone()),
                                    front: position == 1,
                                    random: position == 2,
                                });
                            } else if position == 2 {
                                self.send(Message::TrackMenu(
                                    TrackMenuMessage::AddRandomToAccount {
                                        playlist: playlist.id.0.clone(),
                                        track: Box::new(track.clone()),
                                    },
                                ));
                            } else {
                                self.send(Message::PlaylistEdit(PlaylistEdit::AddToAccount {
                                    playlist: playlist.id.0.clone(),
                                    track: Box::new(track.clone()),
                                    front: position == 1,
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

/// Height the first face of the track menu takes at most, before it scrolls.
const MAIN_MENU_HEIGHT: f32 = 640.0;
/// Pixels of the picture asked for each artist of the author menu.
const ARTIST_PICTURE: u32 = 120;

/// The row that goes back to the first face of the menu.
fn back_item(ui: &mut Ui, face_id: Id) {
    if ui
        .add(MenuItem::new("Indietro").icon(Icon::ChevronLeft))
        .clicked()
    {
        ui.ctx.set(face_id, 0u8);
        ui.ctx.request_repaint();
    }
}
