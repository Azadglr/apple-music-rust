//! The page of the account: who it is, what they listen to, and the way out.

use crate::lang::{fill, tr};
use rust_glass::prelude::*;

use super::settings::{button, figures, group, page, row};
use super::{Confirm, GlassApp};
use crate::theme::{colors, spacing};
use crate::{widgets, App, Message};

const PICTURE: f32 = 112.0;
const SUBSCRIPTION: &str = "https://apps.apple.com/account/subscriptions";
const APPLE_ACCOUNT: &str = "https://account.apple.com";

/// Name of the country of a store, or its code for the less common ones.
fn country(code: &str) -> String {
    let name = match code {
        "it" => tr("Italia"),
        "us" => tr("Stati Uniti"),
        "gb" => tr("Regno Unito"),
        "fr" => tr("Francia"),
        "de" => tr("Germania"),
        "es" => tr("Spagna"),
        "ch" => tr("Svizzera"),
        "at" => tr("Austria"),
        "be" => tr("Belgio"),
        "nl" => tr("Paesi Bassi"),
        "pt" => tr("Portogallo"),
        "pl" => tr("Polonia"),
        "ro" => tr("Romania"),
        "ua" => tr("Ucraina"),
        "ca" => tr("Canada"),
        "br" => tr("Brasile"),
        "jp" => tr("Giappone"),
        _ => return code.to_uppercase(),
    };
    name.to_string()
}

/// How long ago something was done.
fn ago(elapsed: std::time::Duration) -> String {
    match elapsed.as_secs() / 60 {
        0 => tr("Aggiornata adesso").to_string(),
        1 => tr("Aggiornata un minuto fa").to_string(),
        minutes @ 2..=59 => fill("Aggiornata {0} minuti fa", &[&minutes]),
        minutes if minutes < 120 => tr("Aggiornata un'ora fa").to_string(),
        minutes => fill("Aggiornata {0} ore fa", &[&(minutes / 60)]),
    }
}

impl GlassApp {
    pub(super) fn draw_account(&mut self, ui: &mut Ui, app: &App) {
        if !app.services.apple.read().is_some() {
            // Seen only while the welcome slides over this page or away.
            widgets::page_title(ui, tr("Account"), None, app.dark);
            ui.label(tr(
                "Accedi per cercare e ascoltare il catalogo Apple Music.",
            ));
            return;
        }
        page(ui, |ui| {
            self.account_card(ui, app);
            ui.space(spacing::XL);
            let count = |count: usize| count.to_string();
            let playlists = app.playlists.len()
                + app
                    .local_playlists
                    .iter()
                    .filter(|playlist| playlist.apple_id.is_none())
                    .count();
            let plays = app.listening.as_ref().map(|listening| listening.plays);
            figures(
                ui,
                &[
                    (count(app.library.tracks.len()), tr("Brani")),
                    (count(playlists), tr("Playlist|più di una")),
                    (count(app.favourites.len()), tr("Preferiti")),
                    (
                        plays.map_or("–".into(), |n| n.to_string()),
                        tr("Ascolti qui"),
                    ),
                ],
            );
            ui.space(spacing::XL);
            self.most_played(ui, app);
            group(ui, tr("Libreria"), |ui| {
                let text = match app.last_account_sync {
                    _ if app.account_sync_running => tr("Aggiornamento in corso…").to_string(),
                    Some(at) => ago(at.elapsed()),
                    None => tr("In attesa del primo aggiornamento.").to_string(),
                };
                if button(ui, tr("Libreria di Apple Music"), &text, tr("Aggiorna"))
                    && !app.account_sync_running
                {
                    self.send(Message::SyncAccount);
                    self.send(Message::LoadPlaylists);
                }
            });
            group(ui, "Apple", |ui| {
                let text = tr("Piano, rinnovo e pagamenti, sul sito di Apple.");
                if button(ui, tr("Abbonamento"), text, tr("Gestisci")) {
                    self.send(Message::OpenLink(SUBSCRIPTION.into()));
                }
                let text = tr("Dati personali, password e dispositivi.");
                if button(ui, tr("Account Apple"), text, tr("Apri")) {
                    self.send(Message::OpenLink(APPLE_ACCOUNT.into()));
                }
                let text = tr("La musica di questo PC resta qui.");
                let leave = row(ui, tr("Esci da questo PC"), text, 130.0, |ui, width| {
                    let button = Button::new(tr("Esci")).tinted(colors::DANGER).width(width);
                    ui.add(button).clicked()
                });
                if leave {
                    self.confirm = Some(Confirm::SignOut);
                }
            });
        });
    }

    /// The picture, the name and the state of the subscription.
    fn account_card(&mut self, ui: &mut Ui, app: &App) {
        let width = ui.available_width();
        let area = ui.allocate(vec2(width, PICTURE));
        let place = Rect::from_min_size(area.min, vec2(PICTURE, PICTURE));
        let (ink, soft) = (colors::label(app.dark), colors::secondary(app.dark));
        if let Some(image) = self.artwork(app.avatar()) {
            widgets::cover(ui, place, Some(image), PICTURE * 0.5, app.dark);
        } else {
            ui.painter().fill(place, Corner::Capsule, ink.alpha(0.1));
            ui.painter().icon(place.center(), 52.0, Icon::User, soft);
        }
        let profile = app.profile.clone().unwrap_or_default();
        let left = place.max.x + 24.0;
        let room = (area.max.x - left).max(40.0);
        let name = profile.name.as_deref().unwrap_or(tr("Il tuo account"));
        let size = if room < 300.0 { 24.0 } else { 32.0 };
        let name = widgets::fitted(name, room, size);
        let middle = area.center().y;
        widgets::text(
            ui,
            vec2(left, middle - 42.0),
            &name,
            size,
            Weight::Bold,
            ink,
        );
        let mut details = Vec::new();
        details.extend(profile.handle.map(|handle| format!("@{handle}")));
        details.extend(profile.storefront.map(|code| country(&code)));
        let details = widgets::fitted(&details.join(" · "), room, 14.0);
        let at = vec2(left, middle);
        widgets::text(ui, at, &details, 14.0, Weight::Regular, soft);
        let Some(active) = profile.subscribed else {
            return;
        };
        let text = if active {
            tr("Abbonamento attivo")
        } else {
            tr("Nessun abbonamento")
        };
        let layout = ui.layout_text(text, &TextStyle::new(12.5).weight(Weight::Semibold));
        let chip = rect(left, middle + 24.0, layout.size.x + 34.0, 24.0);
        ui.painter().fill(chip, Corner::Capsule, ink.alpha(0.1));
        let icon = if active { Icon::Check } else { Icon::Info };
        ui.painter()
            .icon(vec2(chip.min.x + 14.0, chip.center().y), 13.0, icon, ink);
        let at = vec2(chip.min.x + 24.0, chip.center().y - layout.size.y * 0.5);
        ui.painter().text(at, &layout, ink);
    }

    /// The songs played most on this computer.
    fn most_played(&mut self, ui: &mut Ui, app: &App) {
        let Some(listening) = &app.listening else {
            return;
        };
        if listening.most_played.is_empty() {
            return;
        }
        group(ui, tr("I più ascoltati su questo PC"), |ui| {
            ui.space(6.0);
            for (track, plays) in &listening.most_played {
                let text = match plays {
                    1 => tr("1 ascolto").to_string(),
                    plays => fill("{0} ascolti", &[&plays]),
                };
                let response = self.song_line(ui, track, |ui, area| {
                    let soft = ui.surface.secondary_color();
                    let layout = ui.layout_text(&text, &TextStyle::new(13.0));
                    let at = vec2(area.max.x - layout.size.x, area.center().y);
                    let at = at - vec2(0.0, layout.size.y * 0.5);
                    ui.painter().text(at, &layout, soft);
                });
                if response.clicked() {
                    self.send(Message::PlayTrack(Box::new(track.clone())));
                }
                self.track_menu(ui, &response, track, app);
            }
            ui.space(6.0);
        });
    }

    /// A short row for a song: cover, title, artist, and what `end` draws in
    /// the last 90 points.
    pub(super) fn song_line(
        &mut self,
        ui: &mut Ui,
        track: &am_core::Track,
        end: impl FnOnce(&mut Ui, Rect),
    ) -> Response {
        const END: f32 = 90.0;
        let width = ui.available_width();
        let area = ui.allocate(vec2(width, 54.0));
        let id = ui.make_id(("song-line", &track.id.0));
        let response = ui.interact(id, area, Sense::Click);
        if !area.intersects(&ui.clip) {
            return response;
        }
        ui.ctx.focusable(id);
        ui.ctx.access_label(id, &track.title);
        let (ink, soft) = (ui.surface.text_color(), ui.surface.secondary_color());
        if response.hovered {
            ui.ctx.cursor = rust_glass::context::Cursor::Pointer;
            ui.painter().fill(area.shrink(4.0), 12.0, ink.alpha(0.05));
        }
        let middle = area.center().y;
        let cover = rect(area.min.x + 14.0, middle - 20.0, 40.0, 40.0);
        let image = self.artwork(track.artwork.as_ref());
        widgets::cover(ui, cover, image, 6.0, ui.ctx.theme.dark);
        let left = cover.max.x + 14.0;
        let room = (area.max.x - left - END - 24.0).max(40.0);
        let title = widgets::fitted(&track.title, room, 14.5);
        let artist = widgets::fitted(&track.artist, room, 12.5);
        let at = vec2(left, middle - 18.0);
        widgets::text(ui, at, &title, 14.5, Weight::Medium, ink);
        let at = vec2(left, middle + 2.0);
        widgets::text(ui, at, &artist, 12.5, Weight::Regular, soft);
        end(
            ui,
            rect(area.max.x - END - 18.0, area.min.y, END, area.height()),
        );
        ui.focus_ring(id, area, Corner::Radius(12.0));
        response
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_since_the_last_update_is_in_words() {
        let ago = |seconds| ago(std::time::Duration::from_secs(seconds));
        assert_eq!(ago(20), "Aggiornata adesso");
        assert_eq!(ago(60), "Aggiornata un minuto fa");
        assert_eq!(ago(59 * 60), "Aggiornata 59 minuti fa");
        assert_eq!(ago(100 * 60), "Aggiornata un'ora fa");
        assert_eq!(ago(3 * 3600), "Aggiornata 3 ore fa");
    }
}
