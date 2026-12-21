//! The Properties window of a track: six sections in a rounded glass panel.
//!
//! The tags of a song of Apple Music cannot be changed (Apple has no call for
//! it) and those of a file of this computer are changed with the form of the
//! library, so both are shown here. What the tags have no place for is edited
//! here and kept on this computer.

use am_core::Track;
use rust_glass::prelude::*;
use rust_glass::widgets::dialog::modal;

use super::GlassApp;
use crate::theme::spacing;
use crate::track_menu::{PropertiesData, TrackMenuMessage, TrackProps};
use crate::{App, Message};

const TABS: [&str; 6] = [
    "Dettagli",
    "Copertina",
    "Testi",
    "Opzioni",
    "Ordinamento",
    "File",
];
const KINDS: [&str; 3] = ["Musica", "Podcast", "Audiolibro"];
pub(super) const EQUALIZERS: [&str; 15] = [
    "Nessuno",
    "Acustico",
    "Aumenta bassi",
    "Riduci bassi",
    "Classica",
    "Dance",
    "Elettronica",
    "Hip-hop",
    "Jazz",
    "Latina",
    "Lounge",
    "Pianoforte",
    "Pop",
    "R&B",
    "Rock",
];
/// Height of the scrolling body, so the window fits small screens.
const BODY_HEIGHT: f32 = 400.0;

pub(super) struct PropertiesWindow {
    pub track: Track,
    data: Option<PropertiesData>,
    props: TrackProps,
    tab: usize,
    open: bool,
}

impl PropertiesWindow {
    pub fn new(track: Track) -> Self {
        Self {
            track,
            data: None,
            props: TrackProps::default(),
            tab: 0,
            open: true,
        }
    }
}

impl GlassApp {
    /// Draws the window while it is open. True while it keeps the keyboard.
    pub(super) fn draw_properties(&mut self, ctx: &mut Context) -> bool {
        let Some(mut window) = self.properties.take() else {
            return false;
        };
        let shared = self.app.clone();
        {
            let app = shared.lock();
            if window.data.is_none() {
                if let Some(data) = app
                    .properties_loaded
                    .as_ref()
                    .filter(|data| data.track.id == window.track.id)
                {
                    window.props = data.props.clone();
                    window.data = Some(data.clone());
                    self.send(Message::PropertiesTaken);
                }
            }
        }
        let app = shared.lock();
        let dark = app.dark;
        let mut save = false;
        let mut open = window.open;
        let id = Id::new(("track-properties", window.track.id.0.clone()));
        let mut editing = false;
        modal(ctx, id, &mut open, 620.0, |ui| {
            let title = widgets::fitted(&window.track.title, 540.0, 20.0);
            ui.subheading(&title);
            ui.secondary(&format!("{} — {}", window.track.artist, window.track.album));
            ui.space(spacing::SM);
            ui.segmented(&mut window.tab, &TABS);
            ui.space(spacing::SM);
            let Some(data) = window.data.clone() else {
                ui.secondary("Carico le proprietà…");
                return;
            };
            ScrollArea::new()
                .id("track-properties-body")
                .height(BODY_HEIGHT)
                .show(ui, |ui| match window.tab {
                    0 => editing |= details(ui, &data, &mut window.props, dark),
                    1 => artwork(ui, &data, &app),
                    2 => editing |= lyrics(ui, &mut window.props, &app, &window.track),
                    3 => editing |= options(ui, &mut window.props),
                    4 => editing |= sorting(ui, &data, &mut window.props),
                    _ => file_info(ui, &data),
                });
            ui.space(spacing::SM);
            ui.secondary("Le modifiche restano su questo computer: Apple non ha un campo per queste proprietà.");
            ui.space(spacing::SM);
            ui.horizontal(|ui| {
                if ui.button("Annulla").clicked() {
                    window.open = false;
                }
                if ui.add(Button::new("Salva").icon(Icon::Check)).clicked() {
                    save = true;
                    window.open = false;
                }
            });
        });
        self.text_editing |= editing;
        drop(app);
        if save {
            self.send(Message::TrackMenu(TrackMenuMessage::SaveProperties {
                track_id: window.track.id.0.clone(),
                props: Box::new(window.props.clone()),
            }));
        }
        // The panel closes with its animation: it is kept until it is gone.
        let keep = window.open && open;
        if keep {
            self.properties = Some(window);
        }
        keep
    }
}

use crate::widgets;

fn field(ui: &mut Ui, label: &str, value: &mut String) -> bool {
    ui.secondary(label);
    let response = ui.add(TextEdit::new(value).hint(label).width(540.0));
    ui.space(spacing::XS);
    response.focused
}

fn info(ui: &mut Ui, label: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.secondary(&format!("{label}:"));
        ui.label(if value.is_empty() { "—" } else { value });
    });
}

fn details(ui: &mut Ui, data: &PropertiesData, props: &mut TrackProps, _dark: bool) -> bool {
    let track = &data.track;
    let local = data.local.as_ref();
    ui.checkbox(&mut props.use_work_movement, "Usa opera e movimento");
    ui.space(spacing::SM);
    // These tags are read here: a file of this computer changes them with
    // "Modifica tag del file", a song of Apple cannot be changed.
    info(ui, "Titolo", &track.title);
    info(ui, "Album", &track.album);
    ui.checkbox(&mut props.compilation, "L'album è una compilation");
    info(ui, "Artista", &track.artist);
    info(
        ui,
        "Artista dell'album",
        local.and_then(|l| l.album_artist.as_deref()).unwrap_or(""),
    );
    info(
        ui,
        "Compositore",
        local.and_then(|l| l.composer.as_deref()).unwrap_or(""),
    );
    ui.checkbox(
        &mut props.show_composer_everywhere,
        "Mostra il compositore in tutte le viste",
    );
    let mut focused = field(ui, "Raggruppamento", &mut props.grouping);
    info(
        ui,
        "Genere",
        &local
            .and_then(|l| l.genre.clone())
            .or_else(|| track.info.genre.clone())
            .unwrap_or_default(),
    );
    info(
        ui,
        "Anno",
        &local
            .and_then(|l| l.year)
            .map(|y| y.to_string())
            .unwrap_or_default(),
    );
    info(
        ui,
        "Traccia",
        &track
            .track_number
            .map(|n| n.to_string())
            .unwrap_or_default(),
    );
    info(
        ui,
        "Disco",
        &track.disc_number.map(|n| n.to_string()).unwrap_or_default(),
    );
    ui.secondary("Valutazione (stelle)");
    let mut stars = props.rating as usize;
    if ui
        .segmented(&mut stars, &["Nessuna", "1", "2", "3", "4", "5"])
        .changed
    {
        props.rating = stars as u8;
    }
    focused |= field(ui, "BPM", &mut props.bpm);
    let last = data
        .last_play
        .as_deref()
        .map(|at| format!(", ultimo ascolto {at}"))
        .unwrap_or_default();
    info(
        ui,
        "Riproduzioni",
        &format!("{}{last} (cronologia di questo computer)", data.plays),
    );
    ui.secondary("Commento");
    let mut comment = local.and_then(|l| l.comment.clone()).unwrap_or_default();
    let response = ui.add(
        TextEdit::new(&mut comment)
            .hint("Si modifica con «Modifica tag del file»")
            .width(540.0),
    );
    focused |= response.focused;
    focused
}

fn artwork(ui: &mut Ui, data: &PropertiesData, _app: &App) {
    ui.secondary("Copertina del brano");
    let source = if data.local.is_some() {
        "La copertina di un file di questo computer si cambia con «Modifica tag del file» nel menu del brano."
    } else {
        "La copertina di un brano di Apple Music viene dal catalogo e non si può cambiare: Apple non offre una chiamata per farlo."
    };
    ui.label(source);
}

fn lyrics(ui: &mut Ui, props: &mut TrackProps, app: &App, track: &Track) -> bool {
    ui.secondary("Testo (sostituisce quello di Apple su questo computer)");
    if props.lyrics.is_empty()
        && app.now_playing().is_some_and(|now| now.id == track.id)
        && !app.lyrics().is_empty()
    {
        // The lyrics now shown are offered as the text to edit.
        if ui.button("Parti dal testo attuale").clicked() {
            props.lyrics = app
                .lyrics()
                .iter()
                .map(|line| line.text.as_str())
                .collect::<Vec<_>>()
                .join("\n");
        }
    }
    let response = ui.add(
        TextEdit::new(&mut props.lyrics)
            .hint("Scrivi o incolla il testo, una riga per verso")
            .rows(12)
            .width(540.0),
    );
    response.focused
}

fn options(ui: &mut Ui, props: &mut TrackProps) -> bool {
    ui.secondary("Tipo di contenuto");
    ui.segmented(&mut props.media_kind, &KINDS);
    ui.space(spacing::SM);
    let mut focused = false;
    ui.checkbox(&mut props.start_on, "Inizio");
    if props.start_on {
        focused |= field(ui, "Inizio (m:ss)", &mut props.start);
    }
    ui.checkbox(&mut props.stop_on, "Fine");
    if props.stop_on {
        focused |= field(ui, "Fine (m:ss)", &mut props.stop);
    }
    ui.checkbox(
        &mut props.remember_position,
        "Ricorda la posizione di riproduzione",
    );
    ui.checkbox(
        &mut props.skip_when_shuffling,
        "Salta in riproduzione casuale",
    );
    ui.space(spacing::SM);
    ui.secondary("Regolazione volume");
    ui.add(Slider::new(&mut props.volume_adjust, -100.0..=100.0).step(1.0));
    ui.space(spacing::SM);
    ui.secondary("Equalizzatore");
    for (index, name) in EQUALIZERS.iter().enumerate() {
        ui.radio(&mut props.equalizer, index, name);
    }
    ui.space(spacing::SM);
    ui.secondary("Queste opzioni sono memorizzate ma il motore audio non le applica ancora.");
    focused
}

fn sorting(ui: &mut Ui, data: &PropertiesData, props: &mut TrackProps) -> bool {
    let track = &data.track;
    let mut focused = false;
    info(ui, "Titolo", &track.title);
    focused |= field(ui, "Ordina titolo come", &mut props.sort_title);
    ui.space(spacing::SM);
    info(ui, "Album", &track.album);
    focused |= field(ui, "Ordina album come", &mut props.sort_album);
    ui.space(spacing::SM);
    info(ui, "Artista", &track.artist);
    focused |= field(ui, "Ordina artista come", &mut props.sort_artist);
    ui.space(spacing::SM);
    info(
        ui,
        "Artista dell'album",
        data.local
            .as_ref()
            .and_then(|l| l.album_artist.as_deref())
            .unwrap_or(""),
    );
    focused |= field(
        ui,
        "Ordina artista dell'album come",
        &mut props.sort_album_artist,
    );
    ui.space(spacing::SM);
    info(
        ui,
        "Compositore",
        data.local
            .as_ref()
            .and_then(|l| l.composer.as_deref())
            .unwrap_or(""),
    );
    focused |= field(ui, "Ordina compositore come", &mut props.sort_composer);
    focused
}

fn file_info(ui: &mut Ui, data: &PropertiesData) {
    let track = &data.track;
    let best = track.best_quality();
    let local = data.local.as_ref();
    let kind = if local.is_some() {
        "File audio di questo computer"
    } else {
        "File audio Apple Music"
    };
    info(ui, "Tipo", kind);
    let formats: Vec<String> = track
        .qualities
        .iter()
        .map(|q| format!("{:?}", q.codec))
        .fold(Vec::new(), |mut all, name| {
            if !all.contains(&name) {
                all.push(name);
            }
            all
        });
    info(ui, "Formati audio", &formats.join(", "));
    info(
        ui,
        "Durata",
        &track
            .duration_ms
            .map(|ms| format!("{}:{:02}", ms / 60_000, ms / 1000 % 60))
            .unwrap_or_default(),
    );
    info(
        ui,
        "Dimensione",
        &local
            .map(|l| format!("{:.1} MB", l.size_bytes as f64 / 1_048_576.0))
            .unwrap_or_default(),
    );
    info(
        ui,
        "Bitrate",
        &best
            .and_then(|q| q.bitrate)
            .map(|b| format!("{} kbps", b / 1000))
            .unwrap_or_default(),
    );
    info(
        ui,
        "Frequenza di campionamento",
        &best
            .map(|q| format!("{} Hz", q.sample_rate))
            .unwrap_or_default(),
    );
    info(
        ui,
        "Stato cloud",
        if local.is_some() {
            "Solo su questo computer"
        } else {
            "Server Apple (in streaming)"
        },
    );
    info(ui, "Posizione", local.map_or("Cloud", |l| l.path.as_str()));
    info(ui, "Data di modifica", "");
    info(ui, "Data di aggiunta", "");
    info(ui, "Copyright", "");
}
