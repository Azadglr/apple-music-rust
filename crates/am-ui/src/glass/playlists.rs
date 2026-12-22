//! The playlist overview and the page of one collection of tracks (playlist,
//! album or artist).

use rust_glass::prelude::*;

use super::GlassApp;
use crate::collections::local_playlist_row;
use crate::playlist_view::PlaylistSort;
use crate::theme::{colors, rounded, spacing, Metrics};
use crate::widgets;
use crate::{App, Message, Screen};

/// Width from which the cover sits beside the titles instead of above them.
const SIDE_BY_SIDE: f32 = 620.0;
const BUTTONS: f32 = 44.0;

enum Card<'a> {
    New,
    Local(&'a am_db::Playlist),
    Apple(&'a am_core::Playlist),
}

impl GlassApp {
    pub(super) fn draw_my_playlists(&mut self, ui: &mut Ui, app: &App, metrics: Metrics) {
        widgets::page_title(ui, "Le mie playlist", None, app.dark);
        widgets::section_title(ui, "Personalizzate", app.dark);
        let local: Vec<_> = std::iter::once(Card::New)
            .chain(app.local_playlists.iter().map(Card::Local))
            .collect();
        self.playlist_grid(ui, app, &local, metrics);
        if !app.playlists.is_empty() {
            ui.space(spacing::LG);
            widgets::section_title(ui, "Apple Music", app.dark);
            let apple: Vec<_> = app.playlists.iter().map(Card::Apple).collect();
            self.playlist_grid(ui, app, &apple, metrics);
        }
    }

    fn playlist_grid(&mut self, ui: &mut Ui, app: &App, cards: &[Card<'_>], metrics: Metrics) {
        let columns = metrics.album_columns();
        for row in cards.chunks(columns) {
            ui.grid(columns, spacing::XL, |ui, column| {
                if let Some(card) = row.get(column) {
                    self.playlist_card(ui, app, card);
                }
            });
            ui.space(spacing::XL);
        }
    }

    fn playlist_card(&mut self, ui: &mut Ui, app: &App, card: &Card<'_>) {
        match card {
            Card::New => {
                if new_playlist_card(ui, app.dark).clicked() {
                    self.send(Message::Navigate(Screen::NewPlaylist));
                }
            }
            Card::Local(playlist) => {
                let artwork = app.local_covers.get(&playlist.id);
                let image = self.listed_artwork(artwork);
                let count = track_count(playlist.items.len());
                let response = widgets::album_card(ui, &playlist.name, &count, image, app.dark);
                self.request_card_artwork(response.rect.intersects(&ui.clip), artwork);
                if response.clicked() {
                    self.send(Message::OpenPlaylist(crate::local_playlist_id(playlist.id)));
                }
            }
            Card::Apple(playlist) => {
                let image = self.listed_artwork(playlist.artwork.as_ref());
                let count = playlist.track_count.map(|n| track_count(n as usize));
                let subtitle = count
                    .as_deref()
                    .or(playlist.description.as_deref())
                    .unwrap_or("Apple Music");
                let response = widgets::album_card(ui, &playlist.name, subtitle, image, app.dark);
                self.request_card_artwork(
                    response.rect.intersects(&ui.clip),
                    playlist.artwork.as_ref(),
                );
                if response.clicked() {
                    self.send(Message::OpenPlaylist(playlist.id.0.clone()));
                }
            }
        }
    }

    pub(super) fn draw_detail(&mut self, ui: &mut Ui, app: &App, metrics: Metrics) {
        // Only a playlist can be searched and reordered.
        let playlist = match &app.screen {
            Screen::Playlist(id) => {
                let sort = app.playlist_sort(id);
                let (ordered, shown) = self.playlist_view.arrange(id, &app.detail_tracks, sort);
                Some((id, sort, ordered, shown))
            }
            _ => None,
        };
        // The rows of a playlist in their own order, without a search on, are
        // the ones a drag can move. A local playlist keeps the order in the
        // database; an account playlist saves it on Apple's servers when it
        // is the user's own (`editable`). A sort or a search shows another
        // order than the one stored.
        self.drag_reorder = match playlist.as_ref() {
            Some((id, sort, ..))
                if *sort == PlaylistSort::default()
                    && self.playlist_view.query.trim().is_empty()
                    && (local_playlist_row(id).is_some()
                        || app
                            .detail_playlist
                            .as_ref()
                            .is_some_and(|p| p.id.0 == id.as_str() && p.editable)) =>
            {
                Some((*id).clone())
            }
            _ => None,
        };
        let all = playlist
            .as_ref()
            .map_or(app.detail_tracks.as_slice(), |(_, _, ordered, _)| {
                ordered.as_slice()
            });
        self.detail_header(ui, app, metrics, all);
        if matches!(app.screen, Screen::Playlist(_)) {
            super::downloads::draw_playlist_progress(ui, app);
        }
        ui.space(spacing::XL);
        let about = match &app.screen {
            Screen::Playlist(_) => app.detail_playlist.as_ref(),
            _ => None,
        };
        if let Some(description) = about.and_then(|p| p.description.as_deref()) {
            paragraph(ui, &plain_text(description), colors::secondary(app.dark));
        }
        if let Some((id, sort, ..)) = &playlist {
            if !app.detail_tracks.is_empty() {
                self.playlist_tools(ui, id, *sort);
                ui.space(spacing::MD);
            }
        }
        widgets::divider(ui);
        ui.space(spacing::SM);
        if app.detail_tracks.is_empty() {
            let (title, subtitle) = if app.detail_loading {
                (
                    "Caricamento brani…",
                    "La prima pagina apparirà appena pronta.",
                )
            } else {
                (
                    "Nessun brano",
                    "Aggiungi brani dal menu con il tasto destro.",
                )
            };
            widgets::empty_state(ui, title, subtitle, app.dark);
        } else if let Some((_, _, ordered, shown)) = playlist {
            if shown.is_empty() {
                widgets::empty_state(
                    ui,
                    "Nessun risultato",
                    "Prova con un altro titolo, autore o album.",
                    app.dark,
                );
            } else {
                self.playlist_view.queue = Some(ordered);
                self.draw_tracks(ui, &shown, usize::MAX, app);
                self.playlist_view.queue = None;
            }
        } else {
            self.draw_tracks(ui, &app.detail_tracks, usize::MAX, app);
        }
        if matches!(app.screen, Screen::Playlist(_)) && !app.detail_tracks.is_empty() {
            footer(ui, app);
        }
    }

    /// Search field, sort key and direction of a playlist.
    fn playlist_tools(&mut self, ui: &mut Ui, id: &str, sort: PlaylistSort) {
        let width = ui.available_width().min(420.0);
        let field = ui.add(
            TextEdit::new(&mut self.playlist_view.query)
                .hint("Cerca nella playlist")
                .search()
                .width(width),
        );
        self.text_editing |= field.focused;
        ui.space(spacing::SM);
        let mut index = sort.index();
        let mut descending = sort.descending;
        ui.horizontal(|ui| {
            ui.segmented(&mut index, &["Aggiunta", "Titolo", "Autore"]);
            let (label, icon) = if descending {
                ("Decrescente", Icon::ChevronDown)
            } else {
                ("Crescente", Icon::ChevronUp)
            };
            if ui.add(Button::new(label).icon(icon).clear()).clicked() {
                descending = !descending;
            }
        });
        let chosen = PlaylistSort {
            key: PlaylistSort::key_at(index),
            descending,
        };
        if chosen != sort {
            self.send(Message::SetPlaylistSort(id.to_owned(), chosen));
        }
    }

    /// Cover, titles and actions, laid out as Apple Music does on macOS.
    /// `tracks` is what the buttons play: the collection in the order shown.
    fn detail_header(
        &mut self,
        ui: &mut Ui,
        app: &App,
        metrics: Metrics,
        tracks: &[am_core::Track],
    ) {
        let width = ui.available_width();
        let side = width >= SIDE_BY_SIDE;
        let cover_size = if side {
            232.0
        } else if metrics.compact {
            180.0
        } else {
            200.0
        };
        let height = if side { cover_size } else { cover_size + 168.0 };
        let area = ui.allocate(vec2(width, height));

        let cover = if side {
            rect(area.min.x, area.min.y, cover_size, cover_size)
        } else {
            rect(
                area.center().x - cover_size * 0.5,
                area.min.y,
                cover_size,
                cover_size,
            )
        };
        ui.painter().shadow(
            cover.translate(vec2(0.0, 8.0)),
            Corner::Radius(rounded::COVER),
            24.0,
            Color::rgba(0.0, 0.0, 0.0, 0.18),
        );
        // Albums and editorial playlists of the catalog may have an animation.
        let motion = match &app.screen {
            Screen::Album(id) if id.bytes().all(|b| b.is_ascii_digit()) => {
                Some(format!("albums/{id}"))
            }
            Screen::Playlist(id) if id.starts_with("pl.") => Some(format!("playlists/{id}")),
            _ => None,
        };
        let image = motion
            .and_then(|key| self.motion_cover(ui.ctx, &key, cover_size))
            .or_else(|| self.large_artwork(app.detail_artwork.as_ref()));
        widgets::cover(ui, cover, image, rounded::COVER, app.dark);

        let title = if app.detail_title.is_empty() {
            app.detail_tracks
                .first()
                .map_or("Album", |track| track.album.as_str())
        } else {
            app.detail_title.as_str()
        };
        let subtitle = match &app.screen {
            Screen::Playlist(_) => "Playlist",
            Screen::Artist(_) => "Artista",
            _ => app
                .detail_tracks
                .first()
                .map_or("Apple Music", |track| track.artist.as_str()),
        };
        let meta = summary(app);

        let text_left = if side { cover.max.x + 28.0 } else { area.min.x };
        let text_width = area.max.x - text_left;
        let top = if side {
            area.min.y + 56.0
        } else {
            cover.max.y + 20.0
        };
        let lines = [
            (title, 30.0, Weight::Bold, colors::label(app.dark), 0.0),
            (
                subtitle,
                20.0,
                Weight::Regular,
                crate::song_tone::accent(colors::SYSTEM_BLUE),
                42.0,
            ),
            (
                meta.as_str(),
                13.0,
                Weight::Semibold,
                colors::secondary(app.dark),
                72.0,
            ),
        ];
        for (value, size, weight, color, offset) in lines {
            let value = widgets::fitted(value, text_width, size);
            let layout = ui.layout_text(&value, &TextStyle::new(size).weight(weight));
            let x = if side {
                text_left
            } else {
                area.center().x - layout.size.x * 0.5
            };
            ui.painter().text(vec2(x, top + offset), &layout, color);
        }

        // Play, shuffle and, for playlists, a complete offline download.
        let playlist_id = match &app.screen {
            // Local db: playlists are not Apple Music downloads. Keep their
            // playback actions without showing an action that always fails.
            Screen::Playlist(id) if !id.starts_with("db:") => Some(id.clone()),
            _ => None,
        };
        let download_width = if playlist_id.is_some() {
            if width >= 520.0 { 110.0 } else { 44.0 }
        } else {
            0.0
        };
        let gaps = if playlist_id.is_some() { 2.0 } else { 1.0 };
        let row_width = (150.0 + 130.0 + download_width + spacing::MD * gaps).min(width);
        let row_left = if side {
            text_left
        } else {
            area.center().x - row_width * 0.5
        };
        let row = rect(row_left, area.max.y - BUTTONS, row_width, BUTTONS);
        ui.row_in_rect("detail-actions", row, |ui| {
            ui.spacing = spacing::MD;
            ui.add_enabled(!app.detail_tracks.is_empty(), |ui| {
                if ui
                    .add(
                        Button::new("Riproduci")
                            .icon(Icon::Play)
                            .prominent()
                            .width(150.0),
                    )
                    .clicked()
                {
                    // "Riproduci" plays in order; "Casuale" is the other button.
                    if app.shuffle {
                        self.send(Message::ToggleShuffle);
                    }
                    self.send(Message::PlayTracks {
                        tracks: tracks.to_vec(),
                        start: 0,
                    });
                }
                if ui
                    .add(
                        Button::new("Casuale")
                            .icon(Icon::Flash)
                            .width(130.0)
                            .clear(),
                    )
                    .clicked()
                {
                    self.send(Message::PlayShuffled(tracks.to_vec()));
                }
            });
            if let Some(id) = playlist_id {
                if app.playlist_download().is_some() {
                    ui.add_enabled(false, |ui| {
                        if width >= 520.0 {
                            ui.add(
                                Button::new("Download…")
                                    .icon(Icon::Download)
                                    .width(110.0)
                                    .clear(),
                            );
                        } else {
                            ui.add(Button::icon_only(Icon::Download).clear().width(44.0));
                        }
                    });
                } else if width >= 520.0 {
                    if ui
                        .add(
                            Button::new("Scarica")
                                .icon(Icon::Download)
                                .width(110.0)
                                .clear(),
                        )
                        .clicked()
                    {
                        self.send(Message::DownloadPlaylist(id));
                    }
                } else {
                    let response = ui.add(Button::icon_only(Icon::Download).clear().width(44.0));
                    ui.ctx.access_label(response.id, "Scarica playlist");
                    if response.clicked() {
                        self.send(Message::DownloadPlaylist(id));
                    }
                }
            }
        });
    }
}

fn track_count(count: usize) -> String {
    if count == 1 {
        "1 brano".into()
    } else {
        format!("{count} brani")
    }
}

/// Wrapped text across the page.
fn paragraph(ui: &mut Ui, text: &str, color: Color) {
    if text.is_empty() {
        return;
    }
    let width = ui.available_width();
    let layout = ui.layout_text(text, &TextStyle::new(13.0).wrap(width));
    let area = ui.allocate(vec2(width, layout.size.y));
    ui.painter().text(area.min, &layout, color);
    ui.space(spacing::MD);
}

/// Editorial copy without its HTML tags and common entities.
fn plain_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(open) = rest.find('<') {
        out.push_str(&rest[..open]);
        let Some(close) = rest[open..].find('>') else {
            rest = &rest[open..];
            break;
        };
        if rest[open + 1..].starts_with("br") {
            out.push('\n');
        }
        rest = &rest[open + close + 1..];
    }
    out.push_str(rest);
    out.replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .trim()
        .to_string()
}

/// `2024-05-31T10:00:00Z` as "31 maggio 2024".
fn long_date(iso: &str) -> Option<String> {
    const MONTHS: [&str; 12] = [
        "gennaio",
        "febbraio",
        "marzo",
        "aprile",
        "maggio",
        "giugno",
        "luglio",
        "agosto",
        "settembre",
        "ottobre",
        "novembre",
        "dicembre",
    ];
    let mut parts = iso.get(..10)?.split('-');
    let year: u32 = parts.next()?.parse().ok()?;
    let month: usize = parts.next()?.parse().ok()?;
    let day: u32 = parts.next()?.parse().ok()?;
    let month = MONTHS.get(month.checked_sub(1)?)?;
    Some(format!("{day} {month} {year}"))
}

fn length(minutes: u64) -> String {
    let (hours, rest) = (minutes / 60, minutes % 60);
    match hours {
        0 => format!("{rest} minuti"),
        1 => format!("1 ora e {rest} minuti"),
        _ => format!("{hours} ore e {rest} minuti"),
    }
}

/// Date, size and rights, under the last track of a playlist.
fn footer(ui: &mut Ui, app: &App) {
    let about = app.detail_playlist.as_ref();
    let mut lines = Vec::new();
    if let Some(date) = about.and_then(|p| long_date(p.modified.as_deref()?)) {
        lines.push(date);
    }
    // Partial sums would mislead while pages are still arriving.
    if !app.detail_loading {
        let millis: u64 = app
            .detail_tracks
            .iter()
            .filter_map(|track| track.duration_ms)
            .sum();
        lines.push(format!(
            "{}, {}",
            track_count(app.detail_tracks.len()),
            length(millis / 60_000)
        ));
    }
    if let Some(rights) = about.and_then(|p| p.copyright.as_deref()) {
        lines.push(rights.to_string());
    } else if let Some(curator) = about.and_then(|p| p.curator.as_deref()) {
        lines.push(format!("A cura di {curator}"));
    }
    ui.space(spacing::MD);
    paragraph(ui, &lines.join("\n"), colors::secondary(app.dark));
}

/// Number of tracks, total length and best quality of the open collection.
fn summary(app: &App) -> String {
    let loaded = app.detail_tracks.len();
    let mut parts = vec![track_count(loaded)];
    if app.detail_loading {
        if let Some(total) = app.detail_total.filter(|total| *total as usize > loaded) {
            parts = vec![format!("{loaded} di {total} brani")];
        }
        parts.push("caricamento…".into());
        return parts.join(" · ");
    }
    let minutes = app
        .detail_tracks
        .iter()
        .filter_map(|track| track.duration_ms)
        .sum::<u64>()
        / 60_000;
    if minutes > 0 {
        parts.push(format!("{minutes} min"));
    }
    if let Some(quality) = app
        .detail_tracks
        .iter()
        .find_map(|track| track.tier().badge())
    {
        parts.push(quality.to_string());
    }
    parts.join(" · ")
}

/// The tile that opens the "new playlist" page, sized like the other cards.
fn new_playlist_card(ui: &mut Ui, dark: bool) -> Response {
    let width = ui.available_width();
    let response = ui.allocate_response(vec2(width, width + 62.0), Sense::Click);
    ui.ctx.focusable(response.id);
    ui.ctx.access_label(response.id, "Nuova playlist");
    let tile = rect(response.rect.min.x, response.rect.min.y, width, width);
    let fill = if response.hovered {
        colors::label(dark).alpha(0.10)
    } else {
        colors::grouped(dark)
    };
    ui.painter()
        .fill(tile, Corner::Radius(rounded::COVER), fill);
    ui.painter().icon(
        tile.center(),
        width * 0.24,
        Icon::Plus,
        crate::song_tone::accent(colors::SYSTEM_BLUE),
    );
    widgets::text(
        ui,
        response.rect.min + vec2(0.0, width + 10.0),
        "Nuova playlist",
        15.0,
        Weight::Semibold,
        colors::label(dark),
    );
    ui.focus_ring(response.id, tile, Corner::Radius(rounded::COVER));
    response
}

#[cfg(test)]
mod tests {
    #[test]
    fn footer_and_description_text() {
        assert_eq!(
            super::long_date("2024-05-31T10:00:00Z").as_deref(),
            Some("31 maggio 2024")
        );
        assert_eq!(super::long_date("boh"), None);
        assert_eq!(super::length(135), "2 ore e 15 minuti");
        assert_eq!(super::plain_text("<b>A &amp; B</b><br/>C"), "A & B\nC");
    }
}
