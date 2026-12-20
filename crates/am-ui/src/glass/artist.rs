//! The page of a catalog artist, laid out like the web player's: the photo with
//! the name, the latest release beside the top songs, then one row per kind of
//! release, the similar artists last.

use am_applemusic::artist::{ArtistCard, ArtistPage, ArtistShelf, CardLink, CardShape, Featured};
use rust_glass::prelude::*;

use super::GlassApp;
use crate::theme::{colors, rounded, spacing, Metrics};
use crate::widgets;
use crate::{App, Message};

/// Top songs stacked in one column.
const SONG_ROWS: usize = 3;
const SONG_HEIGHT: f32 = 56.0;

fn open(link: &CardLink) -> Message {
    match link {
        CardLink::Album(id) => Message::OpenAlbum(id.clone()),
        CardLink::Playlist(id) => Message::OpenPlaylist(id.clone()),
        CardLink::Artist { id, name } => Message::OpenArtistPage {
            id: id.clone(),
            name: name.clone(),
        },
        CardLink::Web(url) => Message::OpenWeb(url.clone()),
    }
}

/// A block of text on as many lines as it needs.
fn paragraph(ui: &mut Ui, text: &str, size: f32, color: Color) {
    let width = ui.available_width();
    let layout = ui.layout_text(text, &TextStyle::new(size).wrap(width));
    let area = ui.allocate(vec2(width, layout.size.y));
    ui.painter().text(area.min, &layout, color);
}

impl GlassApp {
    pub(super) fn draw_artist(&mut self, ui: &mut Ui, app: &App, metrics: Metrics, name: &str) {
        let Some(page) = app.artists.pages.get(name) else {
            return;
        };
        self.draw_artist_hero(ui, app, page);
        if app.artists.info.as_deref() == Some(page.name.as_str()) {
            ui.space(spacing::LG);
            draw_artist_info(ui, app, page);
        }
        ui.space(spacing::XL);

        let width = ui.available_width();
        match &page.featured {
            Some(featured) if width >= 760.0 => {
                let side = (width * 0.32).min(360.0);
                ui.horizontal(|ui| {
                    ui.spacing = spacing::XL;
                    ui.vertical(side, |ui| self.draw_featured(ui, app, featured));
                    ui.vertical(width - side - spacing::XL, |ui| {
                        self.draw_top_songs(ui, app, name, page)
                    });
                });
            }
            featured => {
                if let Some(featured) = featured {
                    self.draw_featured(ui, app, featured);
                    ui.space(spacing::XL);
                }
                self.draw_top_songs(ui, app, name, page);
            }
        }

        for (index, shelf) in page.shelves.iter().enumerate() {
            ui.space(spacing::XL);
            // Row 0 is the top songs.
            self.draw_artist_shelf(ui, app, metrics, name, index + 1, shelf);
        }
    }

    fn draw_artist_hero(&mut self, ui: &mut Ui, app: &App, page: &ArtistPage) {
        let width = ui.available_width();
        let height = (width * 0.48).clamp(260.0, 460.0);
        let area = ui.allocate(vec2(width, height));
        let corner = Corner::Radius(rounded::TILE);
        match self.large_artwork(page.hero.as_ref()) {
            Some(image) => {
                // The photo is 2:1. Heads are near the top, so less is cut there.
                let target = width / height;
                let uv = if target > 2.0 {
                    let visible = 2.0 / target;
                    rect(0.0, (1.0 - visible) * 0.25, 1.0, visible)
                } else {
                    let visible = target / 2.0;
                    rect((1.0 - visible) * 0.5, 0.0, visible, 1.0)
                };
                ui.painter().image(area, corner, image, uv, Color::WHITE);
            }
            None => ui.painter().fill(area, corner, Color::BLACK.alpha(0.55)),
        }
        let shade = rect(area.min.x, area.center().y, width, height * 0.5);
        ui.painter().gradient(
            shade,
            corner,
            Color::BLACK.alpha(0.0),
            Color::BLACK.alpha(0.75),
            vec2(0.0, 1.0),
        );

        let size = if width < 560.0 { 32.0 } else { 52.0 };
        let title = widgets::fitted(&page.name, width - 40.0, size);
        let layout = ui.layout_text(&title, &TextStyle::new(size).weight(Weight::Bold));
        ui.painter().text(
            vec2(area.center().x - layout.size.x * 0.5, area.max.y - 140.0),
            &layout,
            Color::WHITE,
        );

        let row = rect(area.center().x - 60.0, area.max.y - 66.0, 120.0, 52.0);
        ui.row_in_rect("artist-actions", row, |ui| {
            ui.spacing = 24.0;
            // "i": biography, origin and genre.
            let info = ui.allocate_response(vec2(44.0, 52.0), Sense::Click);
            ui.ctx.focusable(info.id);
            ui.ctx.access_label(info.id, "Informazioni");
            let alpha = if info.hovered { 0.35 } else { 0.22 };
            let circle = rect(info.rect.min.x, info.rect.min.y + 4.0, 44.0, 44.0);
            ui.painter()
                .fill(circle, Corner::Capsule, Color::WHITE.alpha(alpha));
            let letter = ui.layout_text("i", &TextStyle::new(22.0).weight(Weight::Bold));
            ui.painter()
                .text(circle.center() - letter.size * 0.5, &letter, Color::WHITE);
            if info.clicked() {
                self.send(Message::ArtistInfo(page.name.clone()));
            }

            let play = ui.allocate_response(vec2(52.0, 52.0), Sense::Click);
            ui.ctx.focusable(play.id);
            ui.ctx.access_label(play.id, "Riproduci");
            let alpha = if play.hovered { 0.85 } else { 1.0 };
            ui.painter()
                .fill(play.rect, Corner::Capsule, Color::WHITE.alpha(alpha));
            ui.painter()
                .icon(play.rect.center(), 22.0, Icon::Play, Color::BLACK);
            if play.clicked() && !page.top.is_empty() {
                if app.shuffle {
                    self.send(Message::ToggleShuffle);
                }
                self.send(Message::PlayTracks {
                    tracks: page.top.clone(),
                    start: 0,
                });
            }
        });
    }

    fn draw_featured(&mut self, ui: &mut Ui, app: &App, featured: &Featured) {
        ui.horizontal(|ui| {
            widgets::section_title(ui, &featured.heading, app.dark);
            // As tall as the header beside it, which has the two arrows.
            ui.allocate(vec2(0.0, ui.ctx.theme.control_height));
        });
        let width = ui.available_width();
        let response = ui.allocate_response(vec2(width, 144.0), Sense::Click);
        ui.ctx.focusable(response.id);
        ui.ctx.access_label(response.id, &featured.card.title);
        if response.hovered {
            ui.ctx.cursor = rust_glass::context::Cursor::Pointer;
        }
        let art = rect(response.rect.min.x, response.rect.min.y, 144.0, 144.0);
        let image = self.listed_artwork(featured.card.artwork.as_ref());
        widgets::cover(ui, art, image, rounded::COVER, app.dark);
        self.request_card_artwork(
            response.rect.intersects(&ui.clip),
            featured.card.artwork.as_ref(),
        );
        let text_width = (width - 160.0).max(40.0);
        let lines = [
            (
                &featured.date,
                13.0,
                Weight::Regular,
                colors::secondary(app.dark),
                40.0,
            ),
            (
                &featured.card.title,
                16.0,
                Weight::Semibold,
                colors::label(app.dark),
                62.0,
            ),
            (
                &featured.tracks,
                13.0,
                Weight::Regular,
                colors::secondary(app.dark),
                88.0,
            ),
        ];
        for (value, size, weight, color, top) in lines {
            widgets::text(
                ui,
                response.rect.min + vec2(160.0, top),
                &widgets::fitted(value, text_width, size),
                size,
                weight,
                color,
            );
        }
        ui.focus_ring(response.id, art, Corner::Radius(rounded::COVER));
        if response.clicked() {
            self.send(open(&featured.card.link));
        }
    }

    /// The title of a row with its arrows. Returns the first card to draw.
    #[allow(clippy::too_many_arguments)]
    fn artist_row_header(
        &mut self,
        ui: &mut Ui,
        app: &App,
        artist: &str,
        row: usize,
        title: &str,
        count: usize,
        step: usize,
    ) -> usize {
        let first = app
            .artists
            .first
            .get(&(artist.to_string(), row))
            .copied()
            .unwrap_or(0)
            .min(count.saturating_sub(1));
        let page = |first| Message::ArtistRow {
            artist: artist.to_string(),
            row,
            first,
        };
        ui.horizontal(|ui| {
            widgets::section_title(ui, title, app.dark);
            if count > step {
                if widgets::plain_icon(ui, Icon::ChevronLeft).clicked() {
                    // From the first page, back goes to the last one.
                    let back = first.checked_sub(step);
                    self.send(page(back.unwrap_or((count - 1) / step * step)));
                }
                if widgets::plain_icon(ui, Icon::ChevronRight).clicked() {
                    let next = if first + step < count {
                        first + step
                    } else {
                        0
                    };
                    self.send(page(next));
                }
            }
        });
        first
    }

    fn draw_top_songs(&mut self, ui: &mut Ui, app: &App, artist: &str, page: &ArtistPage) {
        if page.top.is_empty() {
            return;
        }
        let columns = if ui.available_width() >= 620.0 { 2 } else { 1 };
        let step = columns * SONG_ROWS;
        let first =
            self.artist_row_header(ui, app, artist, 0, &page.top_title, page.top.len(), step);
        ui.grid(columns, spacing::LG, |ui, column| {
            let start = first + column * SONG_ROWS;
            for index in start..(start + SONG_ROWS).min(page.top.len()) {
                self.draw_top_song(ui, app, page, index);
            }
        });
    }

    fn draw_top_song(&mut self, ui: &mut Ui, app: &App, page: &ArtistPage, index: usize) {
        let track = &page.top[index];
        let width = ui.available_width();
        let response = ui.allocate_response(vec2(width, SONG_HEIGHT), Sense::Click);
        ui.ctx.focusable(response.id);
        ui.ctx.access_label(response.id, &track.title);
        if response.hovered {
            ui.painter().fill(
                response.rect,
                Corner::Radius(8.0),
                colors::label(app.dark).alpha(0.06),
            );
        }
        let min = response.rect.min;
        let art = rect(min.x + 4.0, min.y + 6.0, 44.0, 44.0);
        let image = self.listed_artwork(track.artwork.as_ref());
        widgets::cover(ui, art, image, rounded::SMALL_COVER, app.dark);
        let visible = response.rect.intersects(&ui.clip);
        self.request_visible_artwork(visible, track.artwork.as_ref());

        let active = app
            .now
            .as_ref()
            .is_some_and(|current| current.id == track.id);
        let color = if active {
            crate::song_tone::accent(colors::SYSTEM_BLUE)
        } else {
            colors::label(app.dark)
        };
        if active {
            widgets::playing_indicator(
                ui,
                response.id.with("playing"),
                rect(min.x + width - 30.0, min.y + 14.0, 24.0, 20.0),
                app.transport == am_audio::Transport::Playing,
                color,
            );
        }
        let secondary = colors::secondary(app.dark);
        let text_width = (width - 72.0).max(40.0);
        let badge = if track.info.explicit { 17.0 } else { 0.0 };
        let title = widgets::fitted(&track.title, text_width - badge, 14.0);
        let layout = ui.layout_text(&title, &TextStyle::new(14.0).weight(Weight::Medium));
        let left = min.x + 60.0;
        ui.painter().text(vec2(left, min.y + 10.0), &layout, color);
        if track.info.explicit {
            let at = vec2(left + layout.size.x + 6.0, min.y + 13.0);
            crate::glyphs::EXPLICIT.draw(ui, at, 11.0, secondary);
        }
        let year = page.top_years.get(index).map_or("", String::as_str);
        let subtitle = if year.is_empty() {
            track.album.clone()
        } else {
            format!("{} · {year}", track.album)
        };
        widgets::text(
            ui,
            vec2(left, min.y + 31.0),
            &widgets::fitted(&subtitle, text_width, 12.0),
            12.0,
            Weight::Regular,
            secondary,
        );

        if response.clicked() {
            self.send(Message::PlayTracks {
                tracks: page.top.clone(),
                start: index,
            });
        }
        if visible || ui.ctx.popup_open(response.id.with("ctx")) {
            self.track_menu(ui, &response, track, app);
        }
    }

    fn draw_artist_shelf(
        &mut self,
        ui: &mut Ui,
        app: &App,
        metrics: Metrics,
        artist: &str,
        row: usize,
        shelf: &ArtistShelf,
    ) {
        let albums = metrics.album_columns();
        let columns = match shelf.shape {
            CardShape::Cover => albums,
            CardShape::Video => albums.saturating_sub(1).max(2),
            CardShape::Circle => albums + 1,
        };
        let count = shelf.cards.len();
        let first = self.artist_row_header(ui, app, artist, row, &shelf.title, count, columns);
        ui.grid(columns, spacing::XL, |ui, column| {
            let Some(card) = shelf.cards.get(first + column) else {
                return;
            };
            match shelf.shape {
                CardShape::Cover => self.draw_cover_card(ui, app, card),
                shape => self.draw_shaped_card(ui, app, card, shape),
            }
        });
    }

    fn draw_cover_card(&mut self, ui: &mut Ui, app: &App, card: &ArtistCard) {
        let image = self.listed_artwork(card.artwork.as_ref());
        let response = widgets::album_card(ui, &card.title, &card.subtitle, image, app.dark);
        let visible = response.rect.intersects(&ui.clip);
        self.request_card_artwork(visible, card.artwork.as_ref());
        if response.clicked() {
            self.send(open(&card.link));
        }
    }

    /// A 16:9 video still, or the round portrait of an artist.
    fn draw_shaped_card(&mut self, ui: &mut Ui, app: &App, card: &ArtistCard, shape: CardShape) {
        let width = ui.available_width();
        let round = shape == CardShape::Circle;
        let picture = if round { width } else { width * 9.0 / 16.0 };
        let below = if round { 36.0 } else { 52.0 };
        let response = ui.allocate_response(vec2(width, picture + below), Sense::Click);
        ui.ctx.focusable(response.id);
        ui.ctx.access_label(response.id, &card.title);
        if response.hovered {
            ui.ctx.cursor = rust_glass::context::Cursor::Pointer;
        }
        let area = rect(response.rect.min.x, response.rect.min.y, width, picture);
        let image = self.listed_artwork(card.artwork.as_ref());
        self.request_card_artwork(response.rect.intersects(&ui.clip), card.artwork.as_ref());
        let corner = if round {
            Corner::Capsule
        } else {
            Corner::Radius(rounded::COVER)
        };
        match image {
            // The still already has the shape of its frame.
            Some(image) => {
                let uv = rect(0.0, 0.0, 1.0, 1.0);
                ui.painter().image(area, corner, image, uv, Color::WHITE);
            }
            None => ui.painter().fill(area, corner, colors::grouped(app.dark)),
        }
        let title = widgets::fitted(&card.title, width, 14.0);
        let layout = ui.layout_text(&title, &TextStyle::new(14.0).weight(Weight::Medium));
        let indent = if round {
            ((width - layout.size.x) * 0.5).max(0.0)
        } else {
            0.0
        };
        ui.painter().text(
            response.rect.min + vec2(indent, picture + 10.0),
            &layout,
            colors::label(app.dark),
        );
        if !round {
            widgets::text(
                ui,
                response.rect.min + vec2(0.0, picture + 32.0),
                &card.subtitle,
                13.0,
                Weight::Regular,
                colors::secondary(app.dark),
            );
        }
        ui.focus_ring(response.id, area, corner);
        if response.clicked() {
            self.send(open(&card.link));
        }
    }
}

fn draw_artist_info(ui: &mut Ui, app: &App, page: &ArtistPage) {
    widgets::section_title(ui, &format!("Informazioni su {}", page.name), app.dark);
    if let Some(bio) = &page.bio {
        paragraph(ui, bio, 14.0, colors::label(app.dark));
        ui.space(spacing::MD);
    }
    let facts = [
        ("Origine", &page.origin),
        ("Data di nascita", &page.born),
        ("Genere", &page.genre),
    ];
    for (label, value) in facts {
        if let Some(value) = value {
            paragraph(
                ui,
                &format!("{label}: {value}"),
                13.0,
                colors::secondary(app.dark),
            );
        }
    }
}
