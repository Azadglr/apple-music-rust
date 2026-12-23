//! The Properties window of a track: six sections in a rounded glass panel.
//!
//! The details, options and sort names of a song of the account's library are
//! its tags on Apple's server: they are read when the window opens and written
//! back by Salva, so every device sees them (see `track_sync`). Lyrics and artwork
//! follow, as files. The media kind stays on this computer, like all the values
//! of a local file.

use am_core::Track;
use rust_glass::prelude::*;
use rust_glass::widgets::dialog::modal;

use super::GlassApp;
use crate::theme::spacing;
use crate::track_menu::{PropertiesData, TrackMenuMessage, TrackProps};
use crate::track_sync::{self, CloudState, EQUALIZERS};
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
/// Height of the scrolling body, so the window fits small screens.
const BODY_HEIGHT: f32 = 400.0;

pub(super) struct PropertiesWindow {
    pub track: Track,
    data: Option<PropertiesData>,
    props: TrackProps,
    pub tab: usize,
    open: bool,
    /// Why the last press of Salva was refused.
    error: Option<String>,
}

impl PropertiesWindow {
    pub fn new(track: Track) -> Self {
        Self {
            track,
            data: None,
            props: TrackProps::default(),
            tab: 0,
            open: true,
            error: None,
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
                    let data = data.clone();
                    window.props = data.props.clone();
                    window.data = Some(data);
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
                ui.secondary("Leggo le proprietà dalla tua libreria Apple…");
                return;
            };
            ScrollArea::new()
                .id("track-properties-body")
                .height(BODY_HEIGHT)
                .show(ui, |ui| match window.tab {
                    0 => editing |= details(ui, &data, &mut window.props, dark),
                    1 => editing |= artwork(ui, &data, &mut window.props, &app, self),
                    2 => editing |= lyrics(ui, &mut window.props, &app, &window.track),
                    3 => editing |= options(ui, &mut window.props),
                    4 => editing |= sorting(ui, &data, &mut window.props),
                    _ => file_info(ui, &data),
                });
            ui.space(spacing::SM);
            match &window.error {
                Some(error) => ui.label(error),
                None => ui.secondary(&sync_note(&data.cloud)),
            };
            ui.space(spacing::SM);
            ui.horizontal(|ui| {
                if ui.button("Annulla").clicked() {
                    window.open = false;
                }
                if ui.add(Button::new("Salva").icon(Icon::Check)).clicked() {
                    // A refused value keeps the form open, so nothing typed
                    // is lost.
                    match track_sync::check(&window.props, &data.cloud) {
                        Ok(()) => {
                            save = true;
                            window.open = false;
                        }
                        Err(error) => window.error = Some(error),
                    }
                }
            });
        });
        self.text_editing |= editing;
        drop(app);
        // Without data there is nothing to save: the button is not drawn.
        if let Some(data) = window.data.as_ref().filter(|_| save) {
            self.send(Message::TrackMenu(TrackMenuMessage::SaveProperties {
                track_id: window.track.id.0.clone(),
                props: Box::new(window.props.clone()),
                cloud: data.cloud.clone(),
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

/// Where the values go when they are saved.
fn sync_note(cloud: &CloudState) -> String {
    match cloud {
        CloudState::Ready(_) => {
            "Le modifiche vengono sincronizzate con la tua libreria Apple su tutti i dispositivi."
                .into()
        }
        CloudState::ThisComputer => "File locale: le modifiche restano su questo computer.".into(),
        CloudState::NotInLibrary => {
            "Il brano non è nella tua libreria Apple: aggiungilo per sincronizzare le modifiche."
                .into()
        }
        CloudState::Unavailable(error) => {
            format!("Libreria Apple non raggiungibile, le modifiche restano qui: {error}")
        }
    }
}

fn field(ui: &mut Ui, label: &str, value: &mut String) -> bool {
    ui.secondary(label);
    let response = ui.add(TextEdit::new(value).hint(label).width(540.0));
    ui.space(spacing::XS);
    response.focused
}

/// An editable Detail field with the original value as a hint. The original is
/// repeated only when the local value differs, keeping the form compact.
fn detail_field(ui: &mut Ui, label: &str, value: &mut String, original: &str) -> bool {
    ui.secondary(label);
    let hint = if original.is_empty() { label } else { original };
    let response = ui.add(TextEdit::new(value).hint(hint).width(540.0));
    if value.as_str() != original && !original.is_empty() {
        ui.secondary(&format!("Originale: {original}"));
    }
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
    let cloud = match &data.cloud {
        CloudState::Ready(tags) => Some(tags.as_ref()),
        _ => None,
    };

    let original_album_artist = cloud
        .map(|tags| tags.album_artist.as_str())
        .or_else(|| local.and_then(|facts| facts.album_artist.as_deref()))
        .unwrap_or("");
    let original_composer = cloud
        .map(|tags| tags.composer.as_str())
        .or_else(|| local.and_then(|facts| facts.composer.as_deref()))
        .unwrap_or("");
    let original_genre = local
        .and_then(|facts| facts.genre.as_deref())
        .or(track.info.genre.as_deref())
        .unwrap_or("");
    let original_year = local
        .and_then(|facts| facts.year)
        .map(|year| year.to_string())
        .unwrap_or_default();
    let original_track = track
        .track_number
        .map(|number| number.to_string())
        .unwrap_or_default();
    let original_disc = track
        .disc_number
        .map(|number| number.to_string())
        .unwrap_or_default();
    let original_comment = local
        .and_then(|facts| facts.comment.as_deref())
        .unwrap_or("");

    ui.checkbox(&mut props.use_work_movement, "Usa opera e movimento");
    ui.space(spacing::SM);
    let mut focused = detail_field(ui, "Titolo", &mut props.title, &track.title);
    focused |= detail_field(ui, "Album", &mut props.album, &track.album);
    ui.checkbox(&mut props.compilation, "L'album è una compilation");
    focused |= detail_field(ui, "Artista", &mut props.artist, &track.artist);
    focused |= detail_field(
        ui,
        "Artista dell'album",
        &mut props.album_artist,
        original_album_artist,
    );
    focused |= detail_field(ui, "Compositore", &mut props.composer, original_composer);
    ui.checkbox(
        &mut props.show_composer_everywhere,
        "Mostra il compositore in tutte le viste",
    );
    focused |= field(ui, "Raggruppamento", &mut props.grouping);
    focused |= detail_field(ui, "Genere", &mut props.genre, original_genre);
    focused |= detail_field(ui, "Anno", &mut props.year, &original_year);
    focused |= detail_field(
        ui,
        "Numero traccia",
        &mut props.track_number,
        &original_track,
    );
    focused |= detail_field(ui, "Totale tracce", &mut props.track_total, "");
    focused |= detail_field(ui, "Numero disco", &mut props.disc_number, &original_disc);
    focused |= detail_field(ui, "Totale dischi", &mut props.disc_total, "");

    ui.secondary("Valutazione (stelle)");
    let mut stars = props.rating as usize;
    if ui
        .segmented(&mut stars, &["Nessuna", "1", "2", "3", "4", "5"])
        .changed
    {
        props.rating = stars as u8;
    }
    focused |= field(ui, "BPM", &mut props.bpm);
    if let Some(tags) = cloud {
        info(
            ui,
            "Riproduzioni su tutti i dispositivi",
            &tags.play_count.to_string(),
        );
    }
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
    focused |= detail_field(ui, "Commento", &mut props.comment, original_comment);
    focused
}

fn artwork(
    ui: &mut Ui,
    data: &PropertiesData,
    props: &mut TrackProps,
    app: &App,
    glass: &GlassApp,
) -> bool {
    let original_path = data
        .local
        .as_ref()
        .and_then(|facts| facts.cover.clone())
        .or_else(|| {
            data.track.artwork.as_ref().and_then(|artwork| {
                artwork
                    .url_template
                    .strip_prefix("file:")
                    .map(str::to_string)
            })
        })
        .unwrap_or_default();
    let custom_path = props.artwork_path.trim().to_string();
    let custom_artwork = local_artwork(&custom_path);
    let original_artwork = data
        .track
        .artwork
        .clone()
        .or_else(|| local_artwork(&original_path));
    let preview = custom_artwork.as_ref().or(original_artwork.as_ref());
    let image = glass.large_artwork(preview);
    let area = ui.allocate_response(vec2(160.0, 160.0), Sense::Hover);
    widgets::cover(ui, area.rect, image, 12.0, app.dark);
    ui.space(spacing::SM);

    ui.secondary("Copertina del brano");
    let focused = detail_field(
        ui,
        "Percorso immagine locale",
        &mut props.artwork_path,
        &original_path,
    );
    let cloud = match &data.cloud {
        CloudState::Ready(tags) => Some(tags.as_ref()),
        _ => None,
    };
    if !custom_path.is_empty() {
        props.artwork_reset = false;
        if ui.button("Annulla immagine scelta").clicked() {
            props.artwork_path.clear();
        }
    } else if cloud.is_some_and(|tags| tags.has_custom_artwork() && tags.catalog_id.is_some()) {
        ui.checkbox(
            &mut props.artwork_reset,
            "Rimetti la copertina originale di Apple Music",
        );
    }
    let source = match (cloud.is_some(), custom_path.is_empty()) {
        (true, true) => "Scrivi il percorso di un'immagine JPEG o PNG per cambiare la copertina.",
        (true, false) => "Premi Salva per caricare l'immagine nella tua libreria Apple.",
        (false, true) => "Uso la copertina del file o del catalogo.",
        (false, false) => "Immagine usata solo su questo computer: il file audio non cambia.",
    };
    ui.label(source);
    focused
}

/// Builds the same `file:` artwork URL used by the local catalog. The existing
/// artwork loader reads this path; no new network or server endpoint is needed.
fn local_artwork(path: &str) -> Option<am_core::Artwork> {
    let path = path.trim();
    if path.is_empty() || path == "file:" {
        return None;
    }
    let url_template = if path.starts_with("file:") {
        path.to_string()
    } else {
        format!("file:{path}")
    };
    Some(am_core::Artwork {
        url_template,
        width: None,
        height: None,
    })
}

fn lyrics(ui: &mut Ui, props: &mut TrackProps, app: &App, track: &Track) -> bool {
    let is_current = app.now_playing().is_some_and(|now| now.id == track.id);
    let has_own = !props.lyrics.trim().is_empty();
    let source = if has_own {
        "Testo personalizzato: sostituisce quello di Apple Music."
    } else if is_current && !app.lyrics().is_empty() {
        "Il brano usa il testo di Apple Music."
    } else {
        "Nessun testo personalizzato: puoi scriverne uno qui."
    };
    ui.secondary(source);
    if !has_own && is_current && !app.lyrics().is_empty() {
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
    let focused = response.focused;
    if has_own && ui.button("Elimina testo personalizzato").clicked() {
        props.lyrics.clear();
    }
    ui.secondary(
        "Il testo personalizzato non ha i tempi: le righe scorrono in modo approssimativo.",
    );
    focused
}

fn options(ui: &mut Ui, props: &mut TrackProps) -> bool {
    ui.secondary("Tipo di contenuto");
    ui.segmented(&mut props.media_kind, &KINDS);
    ui.secondary("Il tipo di contenuto resta su questo computer.");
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
    if !props.start_on && !props.start.is_empty() {
        info(ui, "Inizio salvato (disattivato)", &props.start);
    }
    if !props.stop_on && !props.stop.is_empty() {
        info(ui, "Fine salvata (disattivata)", &props.stop);
    }
    if let Err(error) = props.validate_options() {
        ui.secondary(&format!("Controllo: {error}"));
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
    for (index, (name, _)) in EQUALIZERS.iter().enumerate() {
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
    if ui.button("Ripristina ordinamento").clicked() {
        props.sort_title.clear();
        props.sort_album.clear();
        props.sort_artist.clear();
        props.sort_album_artist.clear();
        props.sort_composer.clear();
    }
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
    info(ui, "Identificativo", &track.id.0);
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
    let file_state = match local {
        Some(facts) if facts.file_exists => "File presente sul disco",
        Some(_) => "File non trovato sul disco",
        None => "Non applicabile: brano Apple Music in streaming",
    };
    info(ui, "Stato file", file_state);
    let unavailable = if local.is_some() {
        "Non esposta dalle API locali"
    } else {
        "Non disponibile per Apple Music"
    };
    info(ui, "Data di modifica", unavailable);
    info(ui, "Data di aggiunta", unavailable);
    info(ui, "Copyright", unavailable);
}

#[cfg(test)]
mod tests {
    use super::local_artwork;

    #[test]
    fn local_artwork_uses_the_existing_file_url_convention() {
        let artwork = local_artwork("C:/covers/custom.png").expect("local artwork");
        assert_eq!(artwork.url_template, "file:C:/covers/custom.png");
        let already_prefixed = local_artwork("file:/covers/custom.png").expect("file URL");
        assert_eq!(already_prefixed.url_template, "file:/covers/custom.png");
        assert!(local_artwork("  ").is_none());
    }
}
