//! The fixed frame of the window: grey sidebar, separator and window buttons.

use rust_glass::prelude::*;

use super::{logo, GlassApp};
use crate::chrome::TITLE_BAR;
use crate::theme::{colors, SIDEBAR_WIDTH};
use crate::widgets;
use crate::{App, Message, Screen};

const ROW: f32 = 30.0;
const HEADER: f32 = 34.0;
const FOOTER: f32 = 80.0;
const INSET: f32 = 10.0;

enum Entry {
    Header(&'static str),
    Item {
        icon: Icon,
        label: String,
        screen: Screen,
    },
}

impl Entry {
    fn item(icon: Icon, label: &str, screen: Screen) -> Self {
        Self::Item {
            icon,
            label: label.to_string(),
            screen,
        }
    }

    fn height(&self) -> f32 {
        match self {
            Self::Header(_) => HEADER,
            Self::Item { .. } => ROW,
        }
    }
}

fn entries(app: &App) -> Vec<Entry> {
    let mut entries = vec![
        Entry::item(Icon::Home, "Home", Screen::Home),
        Entry::item(Icon::Grid, "Esplora", Screen::Browse),
        Entry::item(Icon::Search, "Cerca", Screen::Search),
        Entry::Header("Libreria"),
        Entry::item(Icon::Calendar, "Aggiunti di recente", Screen::RecentlyAdded),
        Entry::item(Icon::Heart, "Preferiti", Screen::Favourites),
        Entry::item(Icon::Eye, "Cronologia", Screen::History),
        Entry::item(Icon::Layers, "Album", Screen::Albums),
        Entry::item(Icon::User, "Artisti", Screen::Artists),
        Entry::item(Icon::Music, "Brani", Screen::Songs),
        Entry::item(Icon::Plus, "Aggiungi brano", Screen::ImportTrack),
        Entry::Header("Playlist"),
        Entry::item(Icon::Folder, "Le mie playlist", Screen::Playlists),
        Entry::item(Icon::Plus, "Crea playlist", Screen::NewPlaylist),
    ];
    entries.extend(app.local_playlists.iter().map(|playlist| {
        Entry::item(
            Icon::Star,
            &playlist.name,
            Screen::Playlist(crate::local_playlist_id(playlist.id)),
        )
    }));
    entries.extend(app.playlists.iter().map(|playlist| {
        Entry::item(
            Icon::Music,
            &playlist.name,
            Screen::Playlist(playlist.id.0.clone()),
        )
    }));
    entries
}

impl GlassApp {
    pub(super) fn draw_sidebar(&mut self, ctx: &mut Context, app: &App, height: f32) {
        let (background, separator) = if app.dark {
            (colors::SIDEBAR_DARK, colors::SEPARATOR_DARK)
        } else {
            (colors::SIDEBAR, colors::SEPARATOR)
        };
        {
            let mut painter = ctx.background();
            painter.fill(
                rect(0.0, 0.0, SIDEBAR_WIDTH, height),
                Corner::Radius(0.0),
                // Lets the light of the song through.
                crate::song_tone::surface(background)
                    .fade(1.0 - 0.45 * crate::song_tone::strength()),
            );
            painter.fill(
                rect(SIDEBAR_WIDTH, 0.0, 1.0, height),
                Corner::Radius(0.0),
                crate::song_tone::surface(separator),
            );
        }

        let logo_color = if app.dark {
            colors::LABEL_DARK
        } else {
            colors::TEXT
        };
        let logo_color = crate::song_tone::text(logo_color);
        logo::draw(ctx, vec2(18.0, TITLE_BAR + 4.0), logo_color);

        let entries = entries(app);
        let top = TITLE_BAR + logo::HEIGHT + 20.0;
        let list = rect(0.0, top, SIDEBAR_WIDTH, (height - top - FOOTER).max(ROW));
        region(ctx, "sidebar-list", list, |ui| {
            ui.spacing = 0.0;
            ScrollArea::new()
                .id("sidebar-scroll")
                .show(ui, |ui| self.draw_entries(ui, app, &entries));
        });

        let footer = rect(0.0, height - FOOTER, SIDEBAR_WIDTH, FOOTER);
        region(ctx, "sidebar-footer", footer, |ui| {
            let account = [
                Entry::item(Icon::User, "Account", Screen::Account),
                Entry::item(Icon::Gear, "Impostazioni", Screen::Settings),
            ];
            self.draw_entries(ui, app, &account);
        });
    }

    /// Draws one column of entries, with a highlight that slides to the
    /// selected one.
    fn draw_entries(&mut self, ui: &mut Ui, app: &App, entries: &[Entry]) {
        let width = ui.available_width();
        let total: f32 = entries.iter().map(Entry::height).sum();
        let area = ui.allocate(vec2(width, total));
        let (label, secondary, selection) = if app.dark {
            (
                colors::LABEL_DARK,
                colors::LABEL_SECONDARY_DARK,
                colors::SELECTION_DARK,
            )
        } else {
            (colors::TEXT, colors::TEXT_SECONDARY, colors::SELECTION)
        };
        let label = crate::song_tone::text(label);
        let secondary = crate::song_tone::text(secondary);
        let selection = crate::song_tone::surface(selection);

        let mut offset = 0.0;
        let mut target = None;
        for entry in entries {
            if matches!(entry, Entry::Item { screen, .. } if *screen == app.screen) {
                target = Some(offset);
            }
            offset += entry.height();
        }
        if let Some(target) = target {
            let id = ui.make_id("sidebar-highlight");
            let y = ui.ctx.animate(id, target, Tuning::SMOOTH);
            let highlight = rect(area.min.x + INSET, area.min.y + y, width - INSET * 2.0, ROW);
            ui.painter().fill(highlight, Corner::Radius(8.0), selection);
        }

        let mut top = area.min.y;
        for (index, entry) in entries.iter().enumerate() {
            let row = rect(area.min.x + INSET, top, width - INSET * 2.0, entry.height());
            top += entry.height();
            match entry {
                Entry::Header(title) => widgets::text(
                    ui,
                    vec2(row.min.x + 8.0, row.min.y + 14.0),
                    title,
                    12.0,
                    Weight::Semibold,
                    secondary,
                ),
                Entry::Item {
                    icon,
                    label: title,
                    screen,
                } => {
                    let id = ui.make_id(("sidebar-item", index));
                    let response = ui.interact(id, row, Sense::Press);
                    ui.ctx.focusable(response.id);
                    ui.ctx.access_label(response.id, title.as_str());
                    let selected = *screen == app.screen;
                    if response.hovered && !selected {
                        ui.painter()
                            .fill(row, Corner::Radius(8.0), selection.alpha(0.45));
                    }
                    let tint = if selected {
                        crate::song_tone::accent(colors::SYSTEM_BLUE)
                    } else {
                        secondary
                    };
                    ui.painter()
                        .icon(vec2(row.min.x + 18.0, row.center().y), 16.0, *icon, tint);
                    widgets::text(
                        ui,
                        vec2(row.min.x + 36.0, row.center().y - 9.0),
                        &widgets::fitted(title, row.width() - 44.0, 14.0),
                        14.0,
                        if selected {
                            Weight::Semibold
                        } else {
                            Weight::Regular
                        },
                        label,
                    );
                    ui.focus_ring(response.id, row, Corner::Radius(8.0));
                    if response.clicked && !selected {
                        // A playlist has to be loaded, not only shown.
                        self.send(match screen {
                            Screen::Playlist(id) => Message::OpenPlaylist(id.clone()),
                            screen => Message::Navigate(screen.clone()),
                        });
                    }
                }
            }
        }
    }

    /// Close, minimise and maximise, where macOS puts them.
    pub(super) fn draw_window_buttons(&mut self, ctx: &mut Context) {
        let Some(window) = self.window else {
            return;
        };
        let maximized = window.is_maximized();
        region(ctx, "window-buttons", rect(12.0, 10.0, 70.0, 20.0), |ui| {
            let buttons = [
                ("Chiudi", Color::hex(0xFF5F57), Icon::Close),
                ("Riduci a icona", Color::hex(0xFEBC2E), Icon::Minus),
                (
                    if maximized {
                        "Ripristina"
                    } else {
                        "Ingrandisci"
                    },
                    Color::hex(0x28C840),
                    if maximized {
                        Icon::ChevronsUpDown
                    } else {
                        Icon::Plus
                    },
                ),
            ];
            let group = rect(12.0, 10.0, 64.0, 20.0);
            let group_hovered = ui
                .ctx
                .input
                .pointer
                .is_some_and(|pointer| group.contains(pointer));
            for (index, (name, color, icon)) in buttons.into_iter().enumerate() {
                let area = rect(12.0 + index as f32 * 22.0, 10.0, 20.0, 20.0);
                let id = ui.make_id(("window-button", index));
                let response = ui.interact(id, area, Sense::Click);
                ui.ctx.focusable(response.id);
                ui.ctx.access_label(response.id, name);
                let pressed = ui
                    .ctx
                    .animate_bool(response.id, response.held, Tuning::PRESS);
                let dot = Rect::from_center_size(area.center(), vec2(13.0, 13.0));
                ui.painter().fill(
                    dot,
                    Corner::Capsule,
                    color.lerp(Color::hex(0x000000), pressed * 0.3),
                );
                if group_hovered {
                    ui.painter()
                        .icon(area.center(), 10.0, icon, Color::rgba(0.0, 0.0, 0.0, 0.65));
                }
                ui.focus_ring(response.id, area, Corner::Capsule);
                if response.clicked {
                    match index {
                        0 => window.close(),
                        1 => window.minimize(),
                        _ => window.toggle_maximize(),
                    }
                }
            }
        });
    }
}
