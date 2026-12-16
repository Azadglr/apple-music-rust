//! Home: the shelves of Apple Music, one row each.

use am_applemusic::home::{HomeItem, HomeSection, ItemKind};
use rust_glass::prelude::*;

use super::GlassApp;
use crate::theme::{spacing, Metrics};
use crate::widgets;
use crate::{App, Message};

/// Songs of a chart listed before "next".
const SONG_ROWS: usize = 5;

impl GlassApp {
    /// Draws the Apple Music shelves, if there are any.
    pub(super) fn draw_shelves(&mut self, ui: &mut Ui, app: &App, metrics: Metrics) -> bool {
        for (index, section) in app.home.sections.iter().enumerate() {
            self.draw_shelf(ui, app, metrics, index, section);
            ui.space(spacing::XL);
        }
        !app.home.sections.is_empty()
    }

    fn draw_shelf(
        &mut self,
        ui: &mut Ui,
        app: &App,
        metrics: Metrics,
        index: usize,
        section: &HomeSection,
    ) {
        let columns = if section.hero {
            metrics.album_columns().saturating_sub(1).max(2)
        } else {
            metrics.album_columns()
        };
        let songs = section.items.is_empty();
        let (count, step) = if songs {
            (section.tracks.len(), SONG_ROWS)
        } else {
            (section.items.len(), columns)
        };
        let first = app
            .home
            .pages
            .get(&index)
            .copied()
            .unwrap_or(0)
            .min(count.saturating_sub(1));

        ui.horizontal(|ui| {
            widgets::section_title(ui, &section.title, app.dark);
            if count > step {
                if widgets::plain_icon(ui, Icon::ChevronLeft).clicked() {
                    // From the first page, back goes to the last one.
                    let page = first.checked_sub(step).unwrap_or((count - 1) / step * step);
                    self.send(Message::HomePage { index, first: page });
                }
                if widgets::plain_icon(ui, Icon::ChevronRight).clicked() {
                    let page = if first + step < count {
                        first + step
                    } else {
                        0
                    };
                    self.send(Message::HomePage { index, first: page });
                }
            }
        });

        if songs {
            let end = (first + SONG_ROWS).min(count);
            self.draw_tracks(ui, &section.tracks[first..end], SONG_ROWS, app);
            return;
        }
        ui.grid(columns, spacing::XL, |ui, column| {
            if let Some(item) = section.items.get(first + column) {
                self.draw_home_card(ui, app, item);
            }
        });
    }

    fn draw_home_card(&mut self, ui: &mut Ui, app: &App, item: &HomeItem) {
        let image = self.listed_artwork(item.artwork.as_ref());
        let response = widgets::album_card(ui, &item.title, &item.subtitle, image, app.dark);
        self.request_visible_artwork(response.rect.intersects(&ui.clip), item.artwork.as_ref());
        if response.clicked() {
            self.send(match item.kind {
                ItemKind::Playlist => Message::OpenPlaylist(item.id.clone()),
                ItemKind::Album => Message::OpenAlbum(item.id.clone()),
                ItemKind::Station => Message::PlayStation(item.id.clone()),
            });
        }
    }
}
