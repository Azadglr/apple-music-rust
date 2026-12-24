//! The page that creates a playlist: its name, where it lives and its first songs.

use crate::lang::{fill, tr};
use rust_glass::prelude::*;

use super::{form, GlassApp};
use crate::collections::NewPlaylistMessage as Change;
use crate::theme::{colors, spacing};
use crate::{widgets, App, Message};

const COVER: f32 = 216.0;
/// Width from which the cover stands beside the fields.
const BESIDE: f32 = 560.0;
const CHOICES: usize = 30;

impl GlassApp {
    pub(super) fn draw_new_playlist(&mut self, ui: &mut Ui, app: &App) {
        widgets::page_title(ui, tr("Crea playlist"), None, app.dark);
        let width = ui.available_width().min(super::settings::PAGE);
        ui.vertical(width, |ui| {
            let beside = width >= BESIDE;
            let share = if beside {
                (COVER + 10.0) / (width - COVER - 10.0 - form::GAP)
            } else {
                1.0
            };
            if beside {
                form::columns(ui, "new-playlist", &[share, 1.0], |ui, column| {
                    if column == 0 {
                        self.new_cover(ui, app);
                    } else {
                        self.new_fields(ui, app);
                    }
                });
            } else {
                self.new_cover(ui, app);
                ui.space(spacing::MD);
                self.new_fields(ui, app);
            }
            ui.space(spacing::XL);
            self.new_songs(ui, app);
        });
    }

    /// The covers of the songs chosen so far, as the playlist will look.
    fn new_cover(&mut self, ui: &mut Ui, app: &App) {
        let area = ui.allocate(vec2(COVER, COVER));
        let corner = Corner::Radius(14.0);
        let ink = colors::label(app.dark);
        let mut covers: Vec<ImageId> = Vec::new();
        for song in &app.new_playlist.songs {
            if let Some(image) = self.artwork(song.artwork.as_ref()) {
                if !covers.contains(&image) {
                    covers.push(image);
                }
            }
        }
        if covers.is_empty() {
            ui.painter().fill(area, corner, ink.alpha(0.07));
            let soft = colors::secondary(app.dark);
            ui.painter().icon(area.center(), 64.0, Icon::Music, soft);
            return;
        }
        let shadow = area.translate(vec2(0.0, 6.0));
        ui.painter()
            .shadow(shadow, corner, 14.0, Color::black(0.22));
        if covers.len() < 4 {
            widgets::cover(ui, area, Some(covers[0]), 14.0, app.dark);
            return;
        }
        let half = COVER * 0.5;
        for (index, image) in covers.iter().take(4).enumerate() {
            let at = vec2((index % 2) as f32 * half, (index / 2) as f32 * half);
            let place = Rect::from_min_size(area.min + at, vec2(half - 1.0, half - 1.0));
            widgets::cover(ui, place, Some(*image), 8.0, app.dark);
        }
    }

    fn new_fields(&mut self, ui: &mut Ui, app: &App) {
        let form = &app.new_playlist;
        let mut name = form.name.clone();
        let field = form::field(ui, tr("Nome"), &mut name, tr("La mia playlist"));
        self.text_editing |= field.focused;
        let submitted = field.focused && ui.ctx.input.take_key(rust_glass::input::Key::Enter);
        if name != form.name {
            self.send(Message::NewPlaylist(Change::Name(name.clone())));
        }
        let mut text = form.description.clone();
        let field = form::field(ui, tr("Descrizione"), &mut text, tr("Facoltativa"));
        self.text_editing |= field.focused;
        if text != form.description {
            self.send(Message::NewPlaylist(Change::Description(text)));
        }
        if app.services.apple.read().is_some() {
            form::columns(ui, "new-place", &[1.0, 1.0], |ui, column| {
                let only_here = column == 1;
                let (icon, title, text) = if only_here {
                    (
                        Icon::Window,
                        tr("Solo su questo PC"),
                        tr("Non va su Apple Music"),
                    )
                } else {
                    (Icon::Share, tr("Tutti i dispositivi"), tr("Su Apple Music"))
                };
                if form::option(ui, icon, title, text, form.only_here == only_here) {
                    self.send(Message::NewPlaylist(Change::OnlyHere(only_here)));
                }
            });
        }
        let ready = !name.trim().is_empty();
        ui.add_enabled(ready, |ui| {
            let label = match form.songs.len() {
                0 => tr("Crea playlist").to_string(),
                1 => tr("Crea con 1 brano").to_string(),
                many => fill("Crea con {0} brani", &[&many]),
            };
            let width = ui.available_width().min(260.0);
            let pressed = widgets::solid_button(ui, &label, Icon::Plus, width).clicked();
            if ready && (pressed || submitted) {
                self.send(Message::CreatePlaylist);
            }
        });
    }

    /// Songs to put in it right away.
    fn new_songs(&mut self, ui: &mut Ui, app: &App) {
        widgets::section_title(ui, tr("Aggiungi qualche brano"), app.dark);
        let mut search = app.new_playlist.search.clone();
        let field = form::field(ui, "", &mut search, tr("Cerca tra i tuoi brani"));
        self.text_editing |= field.focused;
        if search != app.new_playlist.search {
            self.send(Message::NewPlaylist(Change::Search(search)));
        }
        ui.space(spacing::SM);
        let choices = app.new_playlist_choices(CHOICES);
        if choices.is_empty() {
            ui.secondary(tr("Nessun brano trovato nella tua musica."));
        }
        ui.spacing = 0.0;
        for track in choices {
            let chosen = app.new_playlist.has(&track.id.0);
            let response = self.song_line(ui, track, |ui, area| {
                let center = vec2(area.max.x - 14.0, area.center().y);
                let disc = Rect::from_center_size(center, vec2(28.0, 28.0));
                let ink = ui.surface.text_color();
                if chosen {
                    let fill = ui.ctx.theme.accent;
                    ui.painter().fill(disc, Corner::Capsule, fill);
                    ui.painter().icon(center, 15.0, Icon::Check, Color::WHITE);
                } else {
                    ui.painter().fill(disc, Corner::Capsule, ink.alpha(0.1));
                    ui.painter().icon(center, 15.0, Icon::Plus, ink);
                }
            });
            if response.clicked() {
                let toggle = Change::Toggle(Box::new(track.clone()));
                self.send(Message::NewPlaylist(toggle));
            }
        }
    }
}
