//! The page that adds a song of this computer: first the file, then its cover
//! and names, already filled in with what the file says.

use crate::lang::tr;
use rust_glass::prelude::*;

use super::{form, GlassApp};
use crate::local_editor::{EditorMessage, Field};
use crate::theme::{colors, spacing};
use crate::widgets;
use crate::{App, Message};

/// Width from which the cover stands beside the names.
const BESIDE: f32 = 520.0;

impl GlassApp {
    pub(super) fn draw_local_editor(&mut self, ui: &mut Ui, app: &App) {
        let width = ui.available_width().min(760.0);
        let ready = !app.local_editor.audio.trim().is_empty();
        let hint = if ready {
            tr("Controlla i dati e aggiungila: puoi cambiare tutto anche dopo.")
        } else {
            tr("Dalle canzoni del tuo computer alla tua libreria.")
        };
        widgets::page_title(ui, tr("Aggiungi brano"), Some(hint), app.dark);
        ui.vertical(width, |ui| {
            if ready {
                self.song_form(ui, app);
            } else {
                self.song_choice(ui, app);
            }
        });
    }

    /// Where the file is dropped or chosen.
    fn song_choice(&mut self, ui: &mut Ui, app: &App) {
        let width = ui.available_width();
        let area = ui.allocate(vec2(width, 300.0));
        let id = ui.make_id("choose-song");
        let response = ui.interact(id, area, Sense::Click);
        ui.ctx.focusable(id);
        ui.ctx.access_label(id, tr("Scegli un file audio"));
        if response.hovered {
            ui.ctx.cursor = rust_glass::context::Cursor::Pointer;
        }
        let hover = ui
            .ctx
            .animate_bool(id.with("hover"), response.hovered, Tuning::SNAP);
        let hover = hover.clamp(0.0, 1.0);
        let (ink, soft) = (colors::label(app.dark), colors::secondary(app.dark));
        let corner = Corner::Radius(24.0);
        ui.painter()
            .fill(area, corner, ink.alpha(0.06 + 0.04 * hover));
        ui.painter()
            .stroke(area, corner, 1.0, ink.alpha(0.12 + 0.16 * hover));
        let center = area.center();
        let disc = Rect::from_center_size(center - vec2(0.0, 78.0), vec2(72.0, 72.0));
        ui.painter().fill(disc, Corner::Capsule, ink.alpha(0.1));
        ui.painter().icon(disc.center(), 34.0, Icon::Music, ink);
        form::centred(
            ui,
            center - vec2(0.0, 12.0),
            tr("Trascina qui una canzone"),
            20.0,
            ink,
        );
        let kinds = "MP3, M4A, FLAC, WAV, AIFF, OGG, Opus";
        form::centred(ui, center + vec2(0.0, 16.0), kinds, 13.0, soft);
        let pill = Rect::from_center_size(center + vec2(0.0, 74.0), vec2(170.0, 44.0));
        ui.painter()
            .fill(pill, Corner::Capsule, ink.alpha(0.92 + 0.08 * hover));
        form::centred(
            ui,
            pill.center(),
            tr("Scegli un file"),
            15.0,
            colors::canvas(app.dark),
        );
        ui.focus_ring(id, area, corner);
        if response.clicked() {
            self.send(Message::Editor(EditorMessage::BrowseAudio));
        }
        // Without the system's dialog the path has to be written.
        if cfg!(not(windows)) {
            ui.space(spacing::MD);
            self.editor_field(ui, app, Field::Audio, tr("Percorso del file"), "", None);
        }
    }

    fn song_form(&mut self, ui: &mut Ui, app: &App) {
        self.chosen_file(ui, app);
        ui.space(spacing::LG);
        let editor = &app.local_editor;
        let shown = if editor.cover.is_empty() {
            &editor.picture
        } else {
            &editor.cover
        };
        let picture = super::properties::local_artwork(shown);
        let image = self.large_artwork(picture.as_ref());
        let beside = ui.available_width() >= BESIDE;
        let shares: &[f32] = if beside { &[1.0, 2.0] } else { &[1.0] };
        form::columns(ui, "song-names", shares, |ui, column| {
            if column == 0 {
                let side = ui.available_width().min(240.0);
                let area = ui.allocate(vec2(side, side));
                if form::cover(ui, area, image, app.dark) {
                    self.send(Message::Editor(EditorMessage::BrowseCover));
                }
                if form::link(ui, tr("Incolla dagli appunti")) {
                    self.send(Message::Editor(EditorMessage::PasteCover));
                }
                if !editor.cover.is_empty() && form::link(ui, tr("Annulla copertina")) {
                    self.send(Message::Editor(EditorMessage::CoverReady(Some(Ok(
                        String::new(),
                    )))));
                }
            }
            if column == 1 || !beside {
                self.editor_field(ui, app, Field::Title, tr("Titolo"), tr("Titolo"), None);
                self.editor_field(ui, app, Field::Artist, tr("Artista"), tr("Artista"), None);
                self.editor_field(ui, app, Field::Album, tr("Album"), tr("Album"), None);
                form::columns(ui, "song-genre", &[2.0, 1.0], |ui, column| {
                    if column == 0 {
                        self.editor_field(ui, app, Field::Genre, tr("Genere"), "", None);
                    } else {
                        self.editor_field(ui, app, Field::Year, tr("Anno"), "", Some(4));
                    }
                });
            }
        });
        ui.space(spacing::MD);
        ui.collapsing(tr("Altri dettagli"), |ui| {
            form::columns(ui, "song-people", &[1.0, 1.0], |ui, column| {
                let (field, label) = match column {
                    0 => (Field::AlbumArtist, tr("Artista dell'album")),
                    _ => (Field::Composer, tr("Compositore")),
                };
                self.editor_field(ui, app, field, label, "", None);
            });
            ui.space(spacing::XS);
            form::columns(ui, "song-place", &[1.0, 1.0, 4.0], |ui, column| {
                let (field, label, digits) = match column {
                    0 => (Field::TrackNumber, tr("Traccia"), Some(4)),
                    1 => (Field::DiscNumber, tr("Disco"), Some(4)),
                    _ => (Field::Comment, tr("Commento"), None),
                };
                self.editor_field(ui, app, field, label, "", digits);
            });
        });
        ui.space(spacing::LG);
        self.place_choice(ui, app);
        ui.space(spacing::LG);
        ui.horizontal(|ui| {
            if widgets::solid_button(ui, tr("Aggiungi alla libreria"), Icon::Plus, 240.0).clicked()
            {
                self.send(Message::Editor(EditorMessage::Save));
            }
            if ui.add(Button::new(tr("Annulla")).plain()).clicked() {
                self.send(Message::Editor(EditorMessage::Clear));
            }
        });
    }

    /// Whether the song goes on the account too, or stays here.
    fn place_choice(&mut self, ui: &mut Ui, app: &App) {
        if app.services.apple.read().is_none() {
            ui.caption(tr(
                "Resta su questo PC. Con l'accesso ad Apple Music puoi averla ovunque.",
            ));
            return;
        }
        ui.caption(tr("Dove vuoi trovarla"));
        ui.space(spacing::XS);
        let beside = ui.available_width() >= BESIDE;
        let option = |ui: &mut Ui, only_here: bool| {
            let (icon, title, text) = if only_here {
                (
                    Icon::Window,
                    tr("Solo su questo PC"),
                    tr("Non viene inviata ad Apple"),
                )
            } else {
                (
                    Icon::Share,
                    tr("Tutti i dispositivi"),
                    tr("Va nella tua libreria Apple"),
                )
            };
            if form::option(ui, icon, title, text, app.add_only_here == only_here) {
                self.send(Message::Editor(EditorMessage::OnlyHere(only_here)));
            }
        };
        if beside {
            form::columns(ui, "song-place-choice", &[1.0, 1.0], |ui, column| {
                option(ui, column == 1);
            });
        } else {
            option(ui, false);
            ui.space(spacing::XS);
            option(ui, true);
        }
    }

    /// The name of the file, with a way to take another one.
    fn chosen_file(&mut self, ui: &mut Ui, app: &App) {
        let width = ui.available_width();
        let area = ui.allocate(vec2(width, 52.0));
        let (ink, soft) = (colors::label(app.dark), colors::secondary(app.dark));
        ui.painter()
            .fill(area, Corner::Radius(14.0), ink.alpha(0.06));
        let middle = area.center().y;
        ui.painter()
            .icon(vec2(area.min.x + 26.0, middle), 20.0, Icon::Music, soft);
        let path = std::path::Path::new(app.local_editor.audio.trim().trim_matches('"'));
        let name = path.file_name().unwrap_or(path.as_os_str());
        let name = widgets::fitted(&name.to_string_lossy(), width - 160.0, 15.0);
        let at = vec2(area.min.x + 48.0, middle - 9.5);
        widgets::text(ui, at, &name, 15.0, Weight::Medium, ink);
        let right = rect(area.max.x - 92.0, middle - 11.0, 80.0, 22.0);
        if ui.in_rect("change-file", right, |ui| form::link(ui, tr("Cambia file"))) {
            self.send(Message::Editor(EditorMessage::BrowseAudio));
        }
    }

    /// `digits` is given for the fields that hold a number.
    fn editor_field(
        &mut self,
        ui: &mut Ui,
        app: &App,
        field: Field,
        label: &str,
        hint: &str,
        digits: Option<usize>,
    ) {
        let before = app.local_editor.get(field);
        let mut value = before.to_string();
        let response = match digits {
            Some(digits) => form::number(ui, label, &mut value, digits),
            None => form::field(ui, label, &mut value, hint),
        };
        self.text_editing |= response.focused;
        if value != before {
            self.send(Message::Editor(EditorMessage::Changed(field, value)));
        }
    }
}
