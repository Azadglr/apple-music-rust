//! The library and playlist pages reached from the sidebar, and the menu of a
//! track row.

use rust_glass::prelude::*;

use super::GlassApp;
use crate::theme::{spacing, Metrics};
use crate::widgets;
use crate::{App, Message, Screen};

impl GlassApp {
    pub(super) fn draw_recently_added(&mut self, ui: &mut Ui, app: &App) {
        widgets::page_title(ui, "Aggiunti di recente", None, app.dark);
        // Local rows are numbered as they are imported: the highest is newest.
        let mut tracks = app.library.tracks.clone();
        tracks.sort_by_key(|track| std::cmp::Reverse(am_catalog::local_row(track.id.as_str())));
        self.track_page(ui, app, &tracks, "Nessun brano importato");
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

    pub(super) fn draw_my_playlists(&mut self, ui: &mut Ui, app: &App, metrics: Metrics) {
        widgets::page_title(ui, "Le mie playlist", None, app.dark);
        if app.local_playlists.is_empty() && app.playlists.is_empty() {
            widgets::empty_state(
                ui,
                "Nessuna playlist",
                "Creane una dalla sidebar oppure collega Apple Music.",
                app.dark,
            );
            return;
        }
        if !app.local_playlists.is_empty() {
            widgets::section_title(ui, "Personalizzate", app.dark);
            for playlist in &app.local_playlists {
                let label = format!("{} · {} brani", playlist.name, playlist.items.len());
                if widgets::plain_button(ui, &label, Icon::Star).clicked() {
                    self.send(Message::OpenPlaylist(crate::local_playlist_id(playlist.id)));
                }
                widgets::divider(ui);
            }
            ui.space(spacing::XXL);
        }
        if !app.playlists.is_empty() {
            widgets::section_title(ui, "Apple Music", app.dark);
            self.draw_playlists(ui, &app.playlists, usize::MAX, metrics);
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
        context_menu(ui.ctx, target, 290.0, |ui| {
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
                .add(MenuItem::new("Aggiungi alla coda").icon(Icon::Layers))
                .clicked()
            {
                self.send(Message::QueueAdd(vec![track.clone()]));
                ui.ctx.set_popup(menu, false);
            }
            for playlist in &app.local_playlists {
                let label = format!(
                    "Aggiungi a {}",
                    widgets::fitted(&playlist.name, 130.0, 17.0)
                );
                if ui.add(MenuItem::new(&label).icon(Icon::Plus)).clicked() {
                    self.send(Message::AddToPlaylist {
                        playlist: playlist.id,
                        track: Box::new(track.clone()),
                    });
                    ui.ctx.set_popup(menu, false);
                }
            }
            if ui
                .add(MenuItem::new("Nuova playlist…").icon(Icon::Star))
                .clicked()
            {
                self.send(Message::Navigate(Screen::NewPlaylist));
                ui.ctx.set_popup(menu, false);
            }
        });
    }
}
