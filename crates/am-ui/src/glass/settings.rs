//! The Settings page and the audio diagnostics behind it.

use super::welcome::LANGUAGES;
use crate::lang::{fill, tr};
use am_config::{MixLength, PlayerStyle, Transition};
use am_core::AudioFormat;
use rust_glass::prelude::*;
use rust_glass::widgets::segmented::Segmented;
use rust_glass::widgets::toggle::Toggle;

use super::{form, GlassApp};
use crate::downloads::format_bytes;
use crate::local_editor::EditorMessage;
use crate::theme::{colors, spacing, typography};
use crate::{widgets, App, Appearance, Message, Screen};

/// Widest the rows get: beyond it a control is too far from its name.
pub(super) const PAGE: f32 = 760.0;
/// Least room for the words beside a control; with less it goes below them.
const WORDS: f32 = 210.0;
const CONTROL: f32 = 34.0;
const PAD: Vec2 = vec2(18.0, 13.0);

const FORMATS: [(AudioFormat, &str, &str); 4] = [
    (
        AudioFormat::Normal,
        "Normale",
        "AAC a 256 kbps: consuma meno dati.",
    ),
    (
        AudioFormat::Lossless,
        "Lossless",
        "Senza perdita, fino a 48 kHz: come il CD o meglio.",
    ),
    (
        AudioFormat::HiRes,
        "Hi-Res",
        "Senza perdita, fino a 192 kHz: il massimo per ogni canzone.",
    ),
    (
        AudioFormat::Dolby,
        "Dolby",
        "Il mix Dolby Atmos preparato da Apple per le cuffie.",
    ),
];
const STEPS: [f32; 4] = [0.01, 0.02, 0.05, 0.1];

/// Rows on one surface, under a name.
pub(super) fn group(ui: &mut Ui, title: &str, f: impl FnOnce(&mut Ui)) {
    let width = ui.available_width();
    let (ink, soft) = (ui.surface.text_color(), ui.surface.secondary_color());
    if !title.is_empty() {
        let line = ui.allocate(vec2(width, 20.0));
        let at = line.min + vec2(PAD.x, 0.0);
        widgets::text(ui, at, title, 13.0, Weight::Semibold, soft);
        ui.space(spacing::XS);
    }
    let start = ui.next_pos();
    // As tall as it was in the last frame: the rows are only known after it.
    let id = ui.make_id(("group", title));
    let known: f32 = ui.ctx.get(id);
    ui.painter()
        .fill(rect(start.x, start.y, width, known), 18.0, ink.alpha(0.06));
    let inside = Rect {
        min: start,
        max: vec2(start.x + width, ui.max_rect.max.y),
    };
    let (_, used) = ui.in_rect_sized(("group", title), inside, |ui| {
        ui.spacing = 0.0;
        f(ui);
    });
    if (known - used.y).abs() > 0.5 {
        ui.ctx.set(id, used.y);
        ui.ctx.request_repaint();
    }
    ui.allocate(vec2(width, used.y));
    ui.space(spacing::XL);
}

/// A name, what it does and its control, `control` wide.
pub(super) fn row<R>(
    ui: &mut Ui,
    title: &str,
    text: &str,
    control: f32,
    f: impl FnOnce(&mut Ui, f32) -> R,
) -> R {
    let width = ui.available_width();
    let start = ui.next_pos();
    let room = width - PAD.x * 2.0;
    let below = room < control + WORDS;
    let control = control.min(room);
    let words = if below { room } else { room - control - 20.0 };
    let (ink, soft) = (ui.surface.text_color(), ui.surface.secondary_color());
    // Between two rows, not above the first.
    if start.y - ui.max_rect.min.y > 1.0 {
        let line = rect(start.x + PAD.x, start.y, room, 1.0);
        ui.painter().fill(line, 0.0, ink.alpha(0.08));
    }
    let name = TextStyle::new(15.5).weight(Weight::Medium).wrap(words);
    let name = ui.layout_text(title, &name);
    let text = ui.layout_text(text, &TextStyle::new(12.5).wrap(words));
    let tall = name.size.y
        + if text.size.x > 0.0 {
            text.size.y + 3.0
        } else {
            0.0
        };
    let height = if below {
        tall + 10.0 + CONTROL
    } else {
        tall.max(CONTROL)
    } + PAD.y * 2.0;
    let mut at = start + PAD;
    if !below {
        at.y = start.y + (height - tall) * 0.5;
    }
    ui.painter().text(at, &name, ink);
    if text.size.x > 0.0 {
        let at = at + vec2(0.0, name.size.y + 3.0);
        ui.painter().text(at, &text, soft);
    }
    let place = if below {
        vec2(start.x + PAD.x, start.y + height - PAD.y - CONTROL)
    } else {
        vec2(
            start.x + width - PAD.x - control,
            start.y + (height - CONTROL) * 0.5,
        )
    };
    let place = Rect::from_min_size(place, vec2(control, CONTROL));
    let out = ui.in_rect(("row", title), place, |ui| {
        let before = std::mem::replace(&mut ui.ctx.theme.control_height, CONTROL);
        let size = std::mem::replace(&mut ui.ctx.theme.body_size, 13.5);
        let out = f(ui, control);
        ui.ctx.theme.control_height = before;
        ui.ctx.theme.body_size = size;
        out
    });
    ui.allocate(vec2(width, height));
    out
}

/// A row with one of a few choices; returns the one just made.
fn choice(ui: &mut Ui, title: &str, text: &str, on: usize, labels: &[&str]) -> Option<usize> {
    let wide = labels.len() as f32 * 100.0;
    row(ui, title, text, wide, |ui, width| {
        let mut selected = on;
        let control = Segmented::new(&mut selected, labels).width(width);
        ui.add(control);
        (selected != on).then_some(selected)
    })
}

fn switch(ui: &mut Ui, title: &str, text: &str, on: bool) -> bool {
    row(ui, title, text, 60.0, |ui, _| {
        let mut value = on;
        ui.add(Toggle::new(&mut value)).changed()
    })
}

pub(super) fn button(ui: &mut Ui, title: &str, text: &str, label: &str) -> bool {
    row(ui, title, text, 130.0, |ui, width| {
        ui.add(Button::new(label).width(width)).clicked()
    })
}

/// One of the outputs, lit when it is the one in use.
fn output(ui: &mut Ui, key: &str, name: &str, text: &str, on: bool) -> bool {
    let width = ui.available_width();
    let area = ui.allocate(vec2(width, 52.0));
    let id = ui.make_id(("output", key));
    let response = ui.interact(id, area, Sense::Click);
    ui.ctx.focusable(id);
    ui.ctx.access_label(id, name);
    let (ink, soft) = (ui.surface.text_color(), ui.surface.secondary_color());
    if response.hovered {
        ui.ctx.cursor = rust_glass::context::Cursor::Pointer;
        ui.painter().fill(area.shrink(4.0), 12.0, ink.alpha(0.05));
    }
    let middle = area.center().y;
    let left = area.min.x + PAD.x;
    ui.painter()
        .icon(vec2(left + 10.0, middle), 18.0, Icon::Speaker, soft);
    let room = width - PAD.x * 2.0 - 70.0;
    let name = widgets::fitted(name, room, 14.5);
    let weight = if on {
        Weight::Semibold
    } else {
        Weight::Regular
    };
    let top = if text.is_empty() { 9.0 } else { 17.0 };
    widgets::text(
        ui,
        vec2(left + 34.0, middle - top),
        &name,
        14.5,
        weight,
        ink,
    );
    if !text.is_empty() {
        let at = vec2(left + 34.0, middle + 3.0);
        widgets::text(ui, at, text, 12.0, Weight::Regular, soft);
    }
    if on {
        let sign = vec2(area.max.x - PAD.x - 9.0, middle);
        ui.painter().icon(sign, 18.0, Icon::Check, ink);
    }
    ui.focus_ring(id, area, Corner::Radius(12.0));
    response.clicked()
}

/// Draws `f` in a column that is never too wide.
pub(super) fn page(ui: &mut Ui, f: impl FnOnce(&mut Ui)) {
    let width = ui.available_width().min(PAGE);
    ui.vertical(width, f);
}

impl GlassApp {
    pub(super) fn draw_settings(&mut self, ui: &mut Ui, app: &App) {
        widgets::page_title(ui, tr("Impostazioni"), None, app.dark);
        page(ui, |ui| {
            let config = app.services.config.lock().clone();
            self.look_settings(ui, app, &config);
            self.playback_settings(ui, &config);
            self.output_settings(ui, app, &config);
            self.local_settings(ui, app);
            self.storage_settings(ui, app);
            group(ui, tr("Informazioni"), |ui| {
                row(ui, tr("Versione"), "", 130.0, |ui, width| {
                    let soft = ui.surface.secondary_color();
                    let text = env!("CARGO_PKG_VERSION");
                    let layout = ui.layout_text(text, &TextStyle::new(14.0));
                    let place = ui.next_pos();
                    let at = place + vec2(width - layout.size.x, (CONTROL - layout.size.y) * 0.5);
                    ui.painter().text(at, &layout, soft);
                });
                let text = tr("Spazio: play e pausa. N e P: canzone dopo e prima. \
                            + e −: volume. Frecce: avanti e indietro di 5 secondi.");
                row(ui, tr("Scorciatoie da tastiera"), text, 0.0, |_, _| ());
                let text = tr("Cosa sta facendo il motore audio, in tempo reale.");
                if button(ui, tr("Diagnostica audio"), text, tr("Apri")) {
                    self.send(Message::Navigate(Screen::Diagnostics));
                }
                let text = tr("Il registro dell'app, utile se qualcosa non va.");
                if button(ui, tr("File di registro"), text, tr("Apri cartella")) {
                    self.send(Message::OpenLogs);
                }
            });
        });
    }

    fn look_settings(&mut self, ui: &mut Ui, app: &App, config: &am_config::Config) {
        group(ui, tr("Aspetto"), |ui| {
            let mut looks = vec![Appearance::Light, Appearance::Dark];
            let mut labels = vec![tr("Chiaro"), tr("Scuro")];
            // Only Windows tells which one it uses.
            if cfg!(windows) {
                looks.push(Appearance::System);
                labels.push(tr("Automatico"));
            }
            let on = looks.iter().position(|look| *look == app.appearance());
            let text = tr("Automatico segue quello di Windows.");
            if let Some(index) = choice(ui, tr("Tema"), text, on.unwrap_or(0), &labels) {
                self.send(Message::SetAppearance(looks[index]));
            }
            let styles = [PlayerStyle::Classic, PlayerStyle::Immersive];
            let on = usize::from(config.ui.player_style == PlayerStyle::Immersive);
            let text = tr("Si apre dalla copertina nella barra in basso.");
            let labels = [tr("Classico"), tr("Immersivo")];
            if let Some(index) = choice(ui, tr("Player grande"), text, on, &labels) {
                self.send(Message::SetPlayerStyle(styles[index]));
            }
            self.language_setting(ui, config);
        });
    }

    /// The languages of the sign-in screen.
    fn language_setting(&mut self, ui: &mut Ui, config: &am_config::Config) {
        const WIDTH: f32 = 190.0;
        let names: Vec<&str> = LANGUAGES.iter().map(|language| language.name).collect();
        let tag = config
            .ui
            .language
            .as_deref()
            .unwrap_or(crate::lang::DEFAULT);
        let on = LANGUAGES.iter().position(|language| language.tag == tag);
        let mut selected = on.unwrap_or(0);
        let text = tr("Vale per l'app e, dove Apple Music la offre, anche per i suoi titoli.");
        let changed = row(ui, tr("Lingua"), text, WIDTH, |ui, width| {
            ComboBox::new(&mut selected, &names).width(width).show(ui)
        });
        if changed {
            self.send(Message::SetLanguage(LANGUAGES[selected].tag.into()));
        }
    }

    fn playback_settings(&mut self, ui: &mut Ui, config: &am_config::Config) {
        group(ui, tr("Riproduzione"), |ui| {
            let format = config.apple_music.format;
            let on = FORMATS.iter().position(|entry| entry.0 == format);
            let on = on.unwrap_or(0);
            let labels = FORMATS.map(|entry| tr(entry.1));
            let text = fill(
                "{0} Se una canzone non ce l'ha, suona nel migliore disponibile. Vale dalla prossima canzone e per i nuovi download.", &[
                &tr(FORMATS[on].2)
            ]);
            if let Some(index) = choice(ui, tr("Formato delle canzoni"), &text, on, &labels) {
                self.send(Message::SetFormat(FORMATS[index].0));
            }
            let transitions = [Transition::None, Transition::Fade, Transition::AutoMix];
            let chosen = config.audio.transition;
            let on = transitions.iter().position(|entry| *entry == chosen);
            let on = on.unwrap_or(0);
            let text = match chosen {
                Transition::None => tr("Le canzoni si susseguono senza passaggi."),
                Transition::Fade => {
                    tr("Con la dissolvenza una canzone sfuma mentre inizia la successiva.")
                }
                Transition::AutoMix => tr(
                    "AutoMix trova i punti giusti delle due canzoni e le unisce come un DJ, con bassi, \
                     filtri, loop e riverbero, seguendo il tempo e la tonalità. Gli album in ordine \
                     restano come sono.",
                ),
            };
            let labels = [tr("Nessuna"), tr("Dissolvenza"), "AutoMix"];
            if let Some(index) = choice(ui, tr("Transizione tra le canzoni"), text, on, &labels) {
                self.send(Message::SetTransition(transitions[index]));
            }
            match chosen {
                Transition::None => {}
                Transition::Fade => self.fade_length(ui, config.audio.fade_secs),
                Transition::AutoMix => self.mix_length(ui, config.audio.mix_length),
            }
            let text = tr("Finita la coda, continua con canzoni che le somigliano.");
            if switch(ui, tr("Canzoni simili"), text, config.audio.autoplay) {
                self.send(Message::ToggleAutoplay);
            }
            let text = tr("All'avvio ritrovi la coda e la canzone di prima.");
            if switch(
                ui,
                tr("Riprendi da dove eri rimasto"),
                text,
                config.audio.resume_last_queue,
            ) {
                self.send(Message::ToggleResume);
            }
            let text = tr(
                "Tiene in memoria la canzone, così spostarti avanti e indietro \
                        non la riscarica.",
            );
            let on = config.apple_music.cache_track_in_ram;
            if switch(ui, tr("Connessione lenta"), text, on) {
                self.send(Message::ToggleSlowNetwork);
            }
        });
    }

    /// How long two songs overlap.
    fn fade_length(&mut self, ui: &mut Ui, seconds: f32) {
        const VALUE: f32 = 52.0;
        let (least, most) = am_config::AudioConfig::FADES;
        let text = tr(
            "Per quanto le due canzoni suonano insieme. Vale quando la canzone \
                    finisce da sola, non quando la salti.",
        );
        row(
            ui,
            tr("Durata della dissolvenza"),
            text,
            240.0,
            |ui, width| {
                let mut value = seconds;
                let start = ui.next_pos();
                let place = rect(start.x, start.y, width - VALUE, CONTROL);
                let moved = ui.in_rect("fade", place, |ui| {
                    let slider = Slider::new(&mut value, least..=most).width(width - VALUE);
                    ui.add(slider).changed()
                });
                let value = value.round();
                if moved && value != seconds {
                    self.send(Message::SetFade(value));
                }
                let ink = ui.surface.text_color();
                let layout = ui.layout_text(&format!("{value:.0} s"), &TextStyle::new(14.0));
                let at = vec2(
                    start.x + width - layout.size.x,
                    start.y + (CONTROL - layout.size.y) * 0.5,
                );
                ui.painter().text(at, &layout, ink);
            },
        );
    }

    /// How long the passages of AutoMix are.
    fn mix_length(&mut self, ui: &mut Ui, chosen: MixLength) {
        let lengths = [MixLength::Short, MixLength::Medium, MixLength::Long];
        let on = lengths.iter().position(|length| *length == chosen);
        let text = match chosen {
            MixLength::Short => tr("Circa 10 secondi: si passa subito alla canzone dopo."),
            MixLength::Medium => {
                tr("Circa 20 secondi: il tempo di sentire bene entrambe le canzoni.")
            }
            MixLength::Long => tr("Circa 30 secondi: le due canzoni restano insieme a lungo."),
        };
        let labels = [tr("Breve"), tr("Media"), tr("Lunga")];
        let on = on.unwrap_or_default();
        if let Some(index) = choice(ui, tr("Durata del mix"), text, on, &labels) {
            self.send(Message::SetMixLength(lengths[index]));
        }
    }

    fn output_settings(&mut self, ui: &mut Ui, app: &App, config: &am_config::Config) {
        group(ui, tr("Uscita audio"), |ui| {
            let chosen = config.audio.device.as_deref();
            let standard = app.devices.iter().find(|device| device.is_default);
            let name = standard.map_or("", |device| device.name.as_str());
            ui.space(6.0);
            if output(ui, "", tr("Predefinita di sistema"), name, chosen.is_none()) {
                self.send(Message::SelectDevice(None));
            }
            for device in &app.devices {
                let on = chosen == Some(device.key.as_str());
                if output(ui, &device.key, &device.name, "", on) {
                    self.send(Message::SelectDevice(Some(device.key.clone())));
                }
            }
            ui.space(6.0);
            let text = if app.exclusive && app.volume < 1.0 {
                tr("L'app usa la scheda audio da sola. Con il volume al 100% il suono arriva intatto.")
            } else {
                tr(
                    "L'app usa la scheda audio da sola, senza il mixer di Windows. \
                 Le altre app restano mute.",
                )
            };
            if switch(ui, tr("Modalità esclusiva"), text, app.exclusive) {
                self.send(Message::ToggleExclusive);
            }
            let step = config.audio.volume_step;
            let on = (0..STEPS.len())
                .min_by(|a, b| {
                    let far = |index: &usize| (STEPS[*index] - step).abs();
                    far(a).total_cmp(&far(b))
                })
                .unwrap_or(0);
            let text = tr("Quanto cambia con la rotellina e con i tasti + e −.");
            if let Some(index) = choice(
                ui,
                tr("Passo del volume"),
                text,
                on,
                &["1%", "2%", "5%", "10%"],
            ) {
                self.send(Message::SetVolumeStep(STEPS[index]));
            }
        });
    }

    fn local_settings(&mut self, ui: &mut Ui, app: &App) {
        group(ui, tr("Musica di questo PC"), |ui| {
            if cfg!(windows) {
                let text = tr("Aggiunge alla libreria i brani che contiene.");
                if button(ui, tr("Cartelle di musica"), text, tr("Aggiungi")) {
                    self.send(Message::PickFolder);
                }
            } else {
                let mut folder = app.folder_input.clone();
                let text = tr("Scrivi il percorso e premi Invio.");
                let field = row(ui, tr("Cartelle di musica"), text, 320.0, |ui, width| {
                    ui.add(TextEdit::new(&mut folder).hint(tr("Percorso")).width(width))
                });
                self.text_editing |= field.focused;
                if field.changed() {
                    self.send(Message::FolderChanged(folder));
                }
                if field.focused && ui.ctx.input.take_key(rust_glass::input::Key::Enter) {
                    self.send(Message::ImportFolder);
                }
            }
            let folders = &app.library.local_folders;
            if !folders.is_empty() {
                let text = folders.join("\n");
                if button(ui, tr("Cerca brani nuovi"), &text, tr("Cerca")) {
                    self.send(Message::RescanFolders);
                }
            }
            let text = tr("La scelta già pronta quando aggiungi un brano.");
            let on = usize::from(app.add_only_here);
            let labels = [tr("Ovunque"), tr("Solo qui")];
            if let Some(index) = choice(ui, tr("Brani aggiunti"), text, on, &labels) {
                let only_here = EditorMessage::OnlyHere(index == 1);
                self.send(Message::Editor(only_here));
            }
        });
    }

    fn storage_settings(&mut self, ui: &mut Ui, app: &App) {
        #[cfg(windows)]
        group(ui, tr("Link di Apple Music"), |ui| {
            let (text, label) = if crate::link_handler::chosen() {
                (
                    tr("I link di Apple Music si aprono in quest’app."),
                    tr("Cambia"),
                )
            } else {
                (
                    tr(
                        "Scegli “Apple Music Rust” nella pagina di Windows che si apre: i link \
                         degli altri programmi arriveranno qui e non all’app originale.",
                    ),
                    tr("Scegli"),
                )
            };
            if button(ui, tr("Apri i link in quest’app"), text, label) {
                if let Err(error) = crate::link_handler::ask() {
                    tracing::warn!(%error, "links not registered");
                    ui.ctx
                        .toast(None, tr("Windows non ha accettato la richiesta."));
                }
            }
        });
        group(ui, tr("Spazio e dati"), |ui| {
            let covers = app.storage.map(|storage| storage.covers);
            let text = match covers {
                Some(size) => fill(
                    "{0} sul disco. Si riscaricano quando servono.",
                    &[&format_bytes(size)],
                ),
                None => tr("Calcolo lo spazio…").to_string(),
            };
            if button(ui, tr("Copertine salvate"), &text, tr("Svuota")) && covers.is_some() {
                self.send(Message::ClearCovers);
            }
            let records = app.download_records();
            let size = records.iter().map(|record| record.size_bytes).sum();
            let text = match records.len() {
                0 => tr("Nessuna canzone scaricata.").to_string(),
                1 => fill("1 canzone, {0}.", &[&format_bytes(size)]),
                many => fill("{1} canzoni, {0}.", &[&format_bytes(size), &many]),
            };
            if button(ui, tr("Canzoni scaricate"), &text, tr("Apri")) {
                self.send(Message::Navigate(Screen::Downloaded));
            }
            let text = tr("Gli ascolti contati su questo PC.");
            if button(ui, tr("Cronologia"), text, tr("Cancella")) {
                self.confirm = Some(super::Confirm::ClearHistory);
            }
        });
    }

    pub(super) fn draw_diagnostics(&mut self, ui: &mut Ui, app: &App) {
        widgets::page_title(
            ui,
            tr("Diagnostica audio"),
            Some(tr("Dettagli aggiornati dal motore di riproduzione.")),
            app.dark,
        );
        if form::link(ui, tr("Torna alle impostazioni")) {
            self.send(Message::Back);
        }
        ui.space(spacing::MD);
        ui.card(|ui| {
            ui.strong(tr("Percorso audio"));
            ui.label(&format!("{:#?}", app.path));
            if let Some(stats) = &app.stats {
                ui.separator();
                ui.strong(tr("Statistiche in tempo reale"));
                ui.label(&format!("{stats:#?}"));
            }
        });
    }
}

/// A figure over its name, in a row of equal ones.
pub(super) fn figures(ui: &mut Ui, values: &[(String, &str)]) {
    let width = ui.available_width();
    let columns = if width < 480.0 { 2 } else { values.len() };
    let gap = 12.0;
    let each = (width - gap * (columns as f32 - 1.0)) / columns as f32;
    let (ink, soft) = (
        colors::label(ui.ctx.theme.dark),
        ui.surface.secondary_color(),
    );
    for line in values.chunks(columns) {
        let area = ui.allocate(vec2(width, 84.0));
        for (index, (value, name)) in line.iter().enumerate() {
            let x = area.min.x + index as f32 * (each + gap);
            let tile = rect(x, area.min.y, each, area.height());
            ui.painter().fill(tile, 18.0, ink.alpha(0.06));
            let at = tile.min + vec2(16.0, 14.0);
            widgets::text(ui, at, value, typography::SUBTITLE + 2.0, Weight::Bold, ink);
            let at = tile.min + vec2(16.0, 52.0);
            widgets::text(ui, at, name, 13.0, Weight::Regular, soft);
        }
    }
}
