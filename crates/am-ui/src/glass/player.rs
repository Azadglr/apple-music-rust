//! The Liquid Glass player bar anchored to the bottom of the window.

use rust_glass::prelude::*;

use super::GlassApp;
use crate::theme::{self, colors, Metrics};
use crate::widgets;
use crate::{App, Message, Screen};

/// Height of the controls inside the bar.
const CONTROL: f32 = 32.0;

impl GlassApp {
    pub(super) fn draw_player(&mut self, ctx: &mut Context, app: &App, metrics: Metrics) {
        let area = rect(
            metrics.player_x,
            metrics.player_y,
            metrics.player_width,
            metrics.player_height,
        );
        Panel::new("glass-mini-player", area)
            .corner(Corner::Capsule)
            .material(theme::regular(app.dark))
            .padding(if metrics.compact { 8.0 } else { 10.0 })
            .adaptive()
            .show(ctx, |ui| {
                let control_height = ui.ctx.theme.control_height;
                ui.ctx.theme.control_height = CONTROL;
                ui.spacing = 4.0;
                let inner = ui.available();
                if inner.width() >= 600.0 {
                    self.player_wide(ui, app, inner);
                } else {
                    self.player_narrow(ui, app, inner);
                }
                ui.ctx.theme.control_height = control_height;
            });
    }

    fn player_wide(&mut self, ui: &mut Ui, app: &App, inner: Rect) {
        let roomy = inner.width() >= 820.0;
        let left = (inner.width() * 0.30).clamp(190.0, 290.0);
        let right = if roomy { 210.0 } else { 108.0 };
        let height = inner.height();

        let art = rect(inner.min.x + 8.0, inner.center().y - 26.0, 52.0, 52.0);
        self.player_art(ui, app, art);
        let text_width = left - 52.0 - 8.0 - 48.0;
        self.player_titles(ui, app, vec2(art.max.x + 10.0, art.min.y + 6.0), text_width);
        let heart = rect(
            inner.min.x + left - CONTROL,
            inner.center().y - CONTROL * 0.5,
            CONTROL,
            CONTROL,
        );
        self.favourite_button(ui, app, heart);

        let center = rect(
            inner.min.x + left + 8.0,
            inner.min.y,
            inner.width() - left - right - 16.0,
            height,
        );
        let transport = rect(center.center().x - 56.0, center.min.y, 120.0, CONTROL);
        ui.row_in_rect("player-transport", transport, |ui| {
            self.transport_buttons(ui, app, true);
        });
        let timeline = rect(center.min.x, center.max.y - 28.0, center.width(), 28.0);
        self.timeline(ui, app, timeline);

        let trailing = rect(
            inner.max.x - right,
            inner.center().y - CONTROL * 0.5,
            right,
            CONTROL,
        );
        ui.row_in_rect("player-trailing", trailing, |ui| {
            if roomy {
                let icon = ui.allocate(vec2(20.0, CONTROL));
                let color = ui.surface.text_color();
                ui.painter().icon(icon.center(), 18.0, Icon::Volume, color);
                self.volume_slider(ui, app, 84.0);
            } else {
                self.volume_button(ui, app);
            }
            if widgets::plain_icon(ui, Icon::Layers).clicked() {
                self.send(Message::Navigate(Screen::Queue));
            }
            if widgets::plain_icon(ui, Icon::Window).clicked() {
                self.send(Message::Navigate(Screen::FullPlayer));
            }
        });
    }

    fn player_narrow(&mut self, ui: &mut Ui, app: &App, inner: Rect) {
        let art = rect(inner.min.x + 6.0, inner.center().y - 20.0, 40.0, 40.0);
        self.player_art(ui, app, art);
        // Previous and queue give way first when the window gets narrow.
        let full = inner.width() >= 430.0;
        let buttons = if full { 6.0 } else { 4.0 };
        let controls = buttons * (CONTROL + 4.0);
        let text_width = (inner.width() - controls - 62.0).max(40.0);
        self.player_titles(ui, app, vec2(art.max.x + 8.0, art.min.y + 2.0), text_width);
        let row = rect(
            inner.max.x - controls,
            inner.center().y - CONTROL * 0.5,
            controls,
            CONTROL,
        );
        ui.row_in_rect("player-compact", row, |ui| {
            let heart = ui.allocate(vec2(CONTROL, CONTROL));
            self.favourite_button(ui, app, heart);
            self.transport_buttons(ui, app, full);
            self.volume_button(ui, app);
            if full && widgets::plain_icon(ui, Icon::Layers).clicked() {
                self.send(Message::Navigate(Screen::Queue));
            }
        });
        let progress = rect(
            inner.min.x + 20.0,
            inner.max.y - 1.0,
            (inner.width() - 40.0).max(0.0),
            2.0,
        );
        let duration = app.duration_ms().unwrap_or(1).max(1) as f32;
        widgets::playback_progress(ui, progress, app.position_ms() as f32 / duration, app.dark);
    }

    fn player_art(&mut self, ui: &mut Ui, app: &App, area: Rect) {
        let artwork = app.now.as_ref().and_then(|track| track.artwork.as_ref());
        let image = self.artwork(artwork);
        widgets::cover(
            ui,
            area,
            image,
            crate::theme::rounded::SMALL_COVER,
            app.dark,
        );
    }

    fn player_titles(&self, ui: &mut Ui, app: &App, position: Vec2, width: f32) {
        let (title, artist) = app
            .now
            .as_ref()
            .map_or(("Apple Music", "Scegli un brano per iniziare"), |track| {
                (track.title.as_str(), track.artist.as_str())
            });
        let label = ui.surface.text_color();
        let secondary = ui.surface.secondary_color();
        widgets::text(
            ui,
            position,
            &widgets::fitted(title, width, 14.0),
            14.0,
            Weight::Semibold,
            label,
        );
        widgets::text(
            ui,
            position + vec2(0.0, 20.0),
            &widgets::fitted(artist, width, 13.0),
            13.0,
            Weight::Regular,
            secondary,
        );
    }

    fn favourite_button(&mut self, ui: &mut Ui, app: &App, area: Rect) {
        let track = app.now.as_ref();
        let favourite = track.is_some_and(|track| app.favourite_ids.contains(&track.id.0));
        let id = ui.make_id("player-favourite");
        let response = ui.interact(id, area, Sense::Click);
        ui.ctx.focusable(response.id);
        ui.ctx.access_label(
            response.id,
            if favourite {
                "Rimuovi dai preferiti"
            } else {
                "Aggiungi ai preferiti"
            },
        );
        let color = if favourite {
            colors::CONTENT_PINK
        } else if response.hovered && track.is_some() {
            ui.surface.text_color()
        } else {
            ui.surface.tertiary_color()
        };
        ui.painter().icon(area.center(), 17.0, Icon::Heart, color);
        ui.focus_ring(response.id, area, Corner::Capsule);
        if response.clicked {
            if let Some(track) = track {
                self.send(Message::ToggleFavourite(Box::new(track.clone())));
            }
        }
    }

    fn transport_buttons(&mut self, ui: &mut Ui, app: &App, previous: bool) {
        ui.add_enabled(app.now.is_some(), |ui| {
            if previous && widgets::plain_icon(ui, Icon::Backward).clicked() {
                self.send(Message::Previous);
            }
            let playing = app.transport == am_audio::Transport::Playing;
            if widgets::plain_icon(ui, if playing { Icon::Pause } else { Icon::Play }).clicked() {
                self.send(Message::TogglePlay);
            }
            if widgets::plain_icon(ui, Icon::Forward).clicked() {
                self.send(Message::Next);
            }
        });
    }

    /// Elapsed time, scrubber and total duration.
    fn timeline(&mut self, ui: &mut Ui, app: &App, area: Rect) {
        const TIME: f32 = 44.0;
        let duration = app.duration_ms().unwrap_or(1).max(1) as f32;
        let secondary = ui.surface.secondary_color();
        let elapsed = am_platform::format_duration(app.now.as_ref().map(|_| app.position_ms()));
        widgets::text(
            ui,
            vec2(area.min.x, area.center().y - 8.0),
            &elapsed,
            11.0,
            Weight::Regular,
            secondary,
        );
        let total = am_platform::format_duration(app.duration_ms());
        let layout = ui.layout_text(&total, &TextStyle::new(11.0));
        ui.painter().text(
            vec2(area.max.x - layout.size.x, area.center().y - 8.0),
            &layout,
            secondary,
        );
        let width = (area.width() - TIME * 2.0).max(40.0);
        let slider = rect(area.min.x + TIME, area.min.y, width, area.height());
        ui.row_in_rect("player-timeline", slider, |ui| {
            let mut position = app.position_ms() as f32;
            let scrubber = ui.add(
                Slider::new(&mut position, 0.0..=duration)
                    .width(width)
                    .tint(colors::SYSTEM_BLUE),
            );
            if scrubber.changed() {
                self.seeking = true;
                self.send(Message::ScrubberMoved(position));
            } else if self.seeking && !scrubber.held {
                self.seeking = false;
                self.send(Message::SeekReleased);
            }
        });
    }

    fn volume_slider(&mut self, ui: &mut Ui, app: &App, width: f32) {
        let mut volume = app.volume;
        if ui
            .add(Slider::new(&mut volume, 0.0..=1.0).width(width))
            .changed()
        {
            self.send(Message::SetVolume(volume));
        }
    }

    /// A speaker button that opens the volume slider in a glass popup.
    fn volume_button(&mut self, ui: &mut Ui, app: &App) {
        let id = Id::new("player-volume");
        let response = widgets::plain_icon(ui, Icon::Volume);
        if response.clicked() {
            ui.ctx.toggle_popup(id);
        }
        popup(ui.ctx, id, response.rect, 180.0, |ui| {
            self.volume_slider(ui, app, 156.0);
        });
    }
}
