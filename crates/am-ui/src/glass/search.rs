//! The search page, laid out like Apple Music on the web.

use am_applemusic::search::{Item, Kind, Section, SectionKind};
use rust_glass::prelude::*;

use super::GlassApp;
use crate::search::SearchMsg;
use crate::theme::{colors, rounded, spacing, Metrics};
use crate::widgets;
use crate::{App, Message};

/// Entries of the "top results" mix.
const TOP: usize = 12;
/// Songs per column of the songs shelf.
const SONG_ROWS: usize = 4;
/// Height of a horizontal row: cover, title and subtitle.
const ROW: f32 = 64.0;

impl GlassApp {
    pub(super) fn draw_search(&mut self, ui: &mut Ui, app: &App, metrics: Metrics) {
        widgets::page_title(ui, "Cerca", None, app.dark);
        let mut query = app.search.clone();
        let edit = widgets::search_field(ui, &mut query, ui.available_width());
        self.text_editing |= edit.response.focused;
        if edit.response.changed() {
            self.send(Message::SearchChanged(query.clone()));
        }
        if edit.submitted {
            self.send(Message::SearchSubmitted);
        }
        ui.space(spacing::XL);

        let state = &app.search_state;
        let term = app.search.trim();
        if !term.is_empty() && term != state.submitted {
            self.draw_suggestions(ui, app);
        } else if let Some(results) = &app.results {
            if results.sections.is_empty() && results.local.is_empty() {
                widgets::empty_state(
                    ui,
                    "Nessun risultato",
                    "Prova con un artista, un brano o un genere diverso.",
                    app.dark,
                );
                return;
            }
            for (index, section) in results.sections.iter().enumerate() {
                self.draw_section(ui, app, metrics, index, section);
                ui.space(spacing::XL);
            }
            if !results.local.is_empty() {
                widgets::section_title(ui, "Nella tua libreria", app.dark);
                self.draw_tracks(ui, &results.local, 20, app);
            }
        } else if let Some((category, playlists)) = &state.category {
            ui.horizontal(|ui| {
                if widgets::plain_icon(ui, Icon::ChevronLeft).clicked() {
                    self.send(Message::Search(SearchMsg::CloseCategory));
                }
                widgets::section_title(ui, &category.title, app.dark);
            });
            match playlists {
                Some(items) => self.draw_cards(ui, app, metrics.album_columns(), items),
                None => {
                    ui.secondary("Carico la categoria…");
                }
            }
        } else {
            widgets::section_title(ui, "Sfoglia le categorie", app.dark);
            if state.categories.is_empty() {
                self.draw_genres(ui, metrics, usize::MAX);
            } else {
                self.draw_categories(ui, metrics, &state.categories);
            }
        }
    }

    fn draw_suggestions(&mut self, ui: &mut Ui, app: &App) {
        let Some((term, suggestions)) = &app.search_state.suggestions else {
            return;
        };
        // Answers for the previous letters stay until the new ones arrive.
        if !app.search.trim().starts_with(term.as_str()) {
            return;
        }
        for (shown, term) in &suggestions.terms {
            if widgets::plain_button(ui, shown, Icon::Search).clicked() {
                self.send(Message::SearchChanged(term.clone()));
                self.send(Message::SearchSubmitted);
            }
        }
        ui.space(spacing::MD);
        for item in &suggestions.items {
            self.draw_row(ui, app, item, std::slice::from_ref(item));
        }
    }

    fn draw_section(
        &mut self,
        ui: &mut Ui,
        app: &App,
        metrics: Metrics,
        index: usize,
        section: &Section,
    ) {
        let cards = metrics.album_columns();
        let rows = (cards / 2).clamp(1, 3);
        let count = section.items.len();
        let (columns, step) = match section.kind {
            SectionKind::Top => (rows, TOP),
            SectionKind::Songs => (rows, rows * SONG_ROWS),
            _ => (cards, cards),
        };
        let first = app
            .search_state
            .pages
            .get(&index)
            .copied()
            .unwrap_or(0)
            .min(count.saturating_sub(1));
        let paged = section.kind != SectionKind::Top && count > step;

        ui.horizontal(|ui| {
            widgets::section_title(ui, section.kind.title(), app.dark);
            if paged {
                if widgets::plain_icon(ui, Icon::ChevronLeft).clicked() {
                    let page = first.checked_sub(step).unwrap_or((count - 1) / step * step);
                    self.send(Message::Search(SearchMsg::Page(index, page)));
                }
                if widgets::plain_icon(ui, Icon::ChevronRight).clicked() {
                    let page = if first + step < count {
                        first + step
                    } else {
                        0
                    };
                    self.send(Message::Search(SearchMsg::Page(index, page)));
                }
            }
        });

        let shown = &section.items[first..(first + step).min(count)];
        match section.kind {
            SectionKind::Top => {
                for chunk in shown.chunks(columns) {
                    ui.grid(columns, spacing::MD, |ui, column| {
                        if let Some(item) = chunk.get(column) {
                            self.draw_row(ui, app, item, &section.items);
                        }
                    });
                }
            }
            SectionKind::Songs => {
                // Apple fills a column before starting the next one.
                ui.grid(columns, spacing::MD, |ui, column| {
                    for item in shown.iter().skip(column * SONG_ROWS).take(SONG_ROWS) {
                        self.draw_row(ui, app, item, &section.items);
                    }
                });
            }
            _ => self.draw_cards(ui, app, columns, shown),
        }
    }

    fn draw_cards(&mut self, ui: &mut Ui, app: &App, columns: usize, items: &[Item]) {
        for chunk in items.chunks(columns) {
            ui.grid(columns, spacing::XL, |ui, column| {
                let Some(item) = chunk.get(column) else {
                    return;
                };
                let image = self.listed_artwork(item.artwork.as_ref());
                let response = if item.kind == Kind::Artist {
                    artist_card(ui, &item.title, image, app.dark)
                } else {
                    widgets::album_card(ui, &item.title, &item.subtitle, image, app.dark)
                };
                self.request_visible_artwork(
                    response.rect.intersects(&ui.clip),
                    item.artwork.as_ref(),
                );
                if response.clicked() {
                    self.open_item(item, items);
                }
            });
            ui.space(spacing::MD);
        }
    }

    /// Cover on the left, title and type on the right.
    fn draw_row(&mut self, ui: &mut Ui, app: &App, item: &Item, list: &[Item]) {
        let width = ui.available_width();
        let response = ui.allocate_response(vec2(width, ROW), Sense::Click);
        ui.ctx.focusable(response.id);
        ui.ctx.access_label(response.id, &item.title);
        let visible = response.rect.intersects(&ui.clip);
        if visible {
            let dark = app.dark;
            if response.hovered {
                ui.ctx.cursor = rust_glass::context::Cursor::Pointer;
                ui.painter().fill(
                    response.rect,
                    Corner::Radius(10.0),
                    colors::label(dark).alpha(0.06),
                );
            }
            ui.focus_ring(response.id, response.rect, Corner::Radius(10.0));
            let art = rect(
                response.rect.min.x + 8.0,
                response.rect.min.y + 8.0,
                48.0,
                48.0,
            );
            let radius = if item.kind == Kind::Artist {
                24.0
            } else {
                rounded::SMALL_COVER
            };
            let image = self.listed_artwork(item.artwork.as_ref());
            widgets::cover(ui, art, image, radius, dark);
            let room = width - 80.0;
            let badge = if item.explicit { 17.0 } else { 0.0 };
            let title = widgets::fitted(&item.title, room - badge, 15.0);
            let layout = ui.layout_text(&title, &TextStyle::new(15.0).weight(Weight::Semibold));
            let at = response.rect.min + vec2(68.0, 12.0);
            ui.painter().text(at, &layout, colors::label(dark));
            if item.explicit {
                let at = at + vec2(layout.size.x + 6.0, 4.0);
                crate::glyphs::EXPLICIT.draw(ui, at, 11.0, colors::secondary(dark));
            }
            let subtitle = widgets::fitted(&subtitle(item), room, 13.0);
            let at = response.rect.min + vec2(68.0, 36.0);
            widgets::text(
                ui,
                at,
                &subtitle,
                13.0,
                Weight::Regular,
                colors::secondary(dark),
            );
        }
        self.request_visible_artwork(visible, item.artwork.as_ref());
        if response.clicked() {
            self.open_item(item, list);
        }
        if let Some(track) = &item.track {
            if visible || ui.ctx.popup_open(response.id.with("ctx")) {
                self.track_menu(ui, &response, track, app);
            }
        }
    }

    fn draw_categories(&mut self, ui: &mut Ui, metrics: Metrics, categories: &[Item]) {
        let columns = metrics.genre_columns();
        for chunk in categories.chunks(columns) {
            ui.grid(columns, spacing::MD, |ui, column| {
                let Some(item) = chunk.get(column) else {
                    return;
                };
                let width = ui.available_width();
                let response = ui.allocate_response(vec2(width, width * 0.6), Sense::Click);
                ui.ctx.focusable(response.id);
                ui.ctx.access_label(response.id, &item.title);
                let visible = response.rect.intersects(&ui.clip);
                if visible {
                    let image = self.listed_artwork(item.artwork.as_ref());
                    widgets::cover(ui, response.rect, image, rounded::TILE, true);
                    if response.hovered {
                        ui.ctx.cursor = rust_glass::context::Cursor::Pointer;
                        ui.painter().fill(
                            response.rect,
                            Corner::Radius(rounded::TILE),
                            Color::white(0.08),
                        );
                    }
                    ui.focus_ring(response.id, response.rect, Corner::Radius(rounded::TILE));
                    widgets::text(
                        ui,
                        vec2(response.rect.min.x + 14.0, response.rect.max.y - 32.0),
                        &widgets::fitted(&item.title, width - 28.0, 17.0),
                        17.0,
                        Weight::Bold,
                        colors::LABEL_ON_COLOR,
                    );
                }
                self.request_visible_artwork(visible, item.artwork.as_ref());
                if response.clicked() {
                    self.send(Message::Search(SearchMsg::OpenCategory(Box::new(
                        item.clone(),
                    ))));
                }
            });
            ui.space(spacing::MD);
        }
    }

    fn open_item(&mut self, item: &Item, list: &[Item]) {
        let id = item.id.clone();
        match item.kind {
            Kind::Song => {
                // The other songs of the same list play after the chosen one.
                let songs: Vec<_> = list.iter().filter_map(|i| i.track.clone()).collect();
                if let Some(start) = songs.iter().position(|track| track.id.0 == id) {
                    self.send(Message::PlayTracks {
                        tracks: songs,
                        start,
                    });
                }
            }
            Kind::Album => self.send(Message::OpenAlbum(id)),
            Kind::Playlist => self.send(Message::OpenPlaylist(id)),
            Kind::Station => self.send(Message::PlayStation(id)),
            Kind::Artist => self.send(Message::OpenArtistPage {
                id,
                name: item.title.clone(),
            }),
            Kind::Category => {
                self.send(Message::Search(SearchMsg::OpenCategory(Box::new(
                    item.clone(),
                ))));
            }
            // There is no video player: Apple Music's own page opens.
            Kind::Video => {
                if let Some(url) = &item.url {
                    if let Err(error) = am_platform::open_url(url) {
                        tracing::warn!(%error, "apertura del video fallita");
                    }
                }
            }
        }
    }
}

/// "Brano · Artista", as Apple Music describes a mixed result.
fn subtitle(item: &Item) -> String {
    let kind = match item.kind {
        Kind::Artist => "Artista",
        Kind::Song => "Brano",
        Kind::Album => "Album",
        Kind::Playlist => "Playlist",
        Kind::Station => return "Stazione".into(),
        Kind::Video => "Video musicale",
        Kind::Category => "Categoria",
    };
    if item.kind == Kind::Artist || item.subtitle.is_empty() {
        kind.into()
    } else {
        format!("{kind} · {}", item.subtitle)
    }
}

/// A round portrait with the name centred under it.
fn artist_card(ui: &mut Ui, name: &str, image: Option<ImageId>, dark: bool) -> Response {
    let width = ui.available_width();
    let response = ui.allocate_response(vec2(width, width + 40.0), Sense::Click);
    ui.ctx.focusable(response.id);
    ui.ctx.access_label(response.id, name);
    if !response.rect.intersects(&ui.clip) {
        return response;
    }
    if response.hovered {
        ui.ctx.cursor = rust_glass::context::Cursor::Pointer;
    }
    let art = rect(response.rect.min.x, response.rect.min.y, width, width);
    widgets::cover(ui, art, image, width * 0.5, dark);
    ui.focus_ring(response.id, response.rect, Corner::Radius(rounded::COVER));
    let layout = ui.layout_text(
        &widgets::fitted(name, width, 14.0),
        &TextStyle::new(14.0).weight(Weight::Semibold),
    );
    let x = response.rect.center().x - layout.size.x * 0.5;
    ui.painter().text(
        vec2(x, response.rect.min.y + width + 12.0),
        &layout,
        colors::label(dark),
    );
    response
}
