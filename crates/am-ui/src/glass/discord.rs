//! Rich Presence preferences use the same rows and switches as playback.
use am_config::{DiscordConfig, DiscordDisplay, DiscordPause};
use rust_glass::prelude::*;

use super::settings::{button, choice, group, row, switch};
use super::GlassApp;
use crate::discord::{application_id, valid_id, Status};
use crate::lang::{fill, tr};
use crate::Message;

impl GlassApp {
    pub(super) fn discord_settings(&mut self, ui: &mut Ui, config: &DiscordConfig, status: Status) {
        group(ui, "Discord", |ui| {
            let edit = Id::new("discord-application-id");
            let current = application_id(config);
            if let Some(mut draft) = ui.ctx.get::<Option<String>>(edit) {
                let help = tr("Create a Discord application and copy its public ID. No token or password is needed.");
                if button(ui, tr("Discord Developer Portal"), help, tr("Open")) {
                    self.send(Message::OpenLink(
                        "https://discord.com/developers/applications".into(),
                    ));
                }
                let label = tr("Application ID");
                let response = row(ui, label, "", 260.0, |ui, width| {
                    ui.add(TextEdit::new(&mut draft).width(width))
                });
                ui.ctx.access_label(response.id, label);
                self.text_editing |= response.focused;
                if response.changed() {
                    // Do not accidentally extract an ID from a pasted token or URL.
                    draft = draft.trim().to_string();
                    if !draft.bytes().all(|b| b.is_ascii_digit()) || draft.len() > 20 {
                        draft.clear();
                    }
                    ui.ctx.set(edit, Some(draft.clone()));
                }
                let ready = valid_id(&draft);
                let notice = if !ready && !draft.is_empty() {
                    tr("Check the application ID.")
                } else {
                    tr("Saving turns on Rich Presence. Local files and live radio stay private.")
                };
                let (cancel, save) = row(ui, tr("Rich Presence"), notice, 230.0, |ui, width| {
                    ui.row_in_rect("discord-actions", ui.max_rect, |ui| {
                        ui.spacing = 8.0;
                        let each = (width - ui.spacing) / 2.0;
                        let cancel = ui.add(Button::new(tr("Cancel")).width(each)).clicked();
                        let save = ui.add_enabled(ready, |ui| {
                            ui.add(Button::new(tr("Save")).width(each)).clicked()
                        });
                        (cancel, save)
                    })
                });
                if cancel || (ready && save) {
                    ui.ctx.set(edit, None::<String>);
                    if !cancel {
                        self.send(Message::SetDiscord(DiscordConfig {
                            application_id: draft,
                            enabled: true,
                            ..config.clone()
                        }));
                    }
                }
                return;
            }
            let intro = tr("Show the song and artist on your Discord profile. Local files and live radio stay private.");
            if !valid_id(current) {
                if button(ui, tr("Rich Presence"), intro, tr("Set Up Discord")) {
                    ui.ctx.set(edit, Some(String::new()));
                }
                return;
            }
            let notice = match status {
                _ if !config.enabled => intro,
                Status::Waiting => tr("Waiting for the Discord desktop app…"),
                Status::Ready => tr("Connected. Start a song to share it."),
                Status::Sharing => tr("Sharing your music on Discord."),
                Status::Rejected => tr("Discord declined the activity. Check the application ID."),
            };
            let mut changed = config.clone();
            if switch(ui, tr("Rich Presence"), notice, config.enabled) {
                changed.enabled = !config.enabled;
            }
            if button(ui, tr("Application ID"), current, tr("Change")) {
                ui.ctx.set(edit, Some(current.to_owned()));
            }
            if config.enabled {
                let display = [
                    DiscordDisplay::App,
                    DiscordDisplay::Song,
                    DiscordDisplay::Artist,
                ];
                let labels = [tr("App"), tr("Song"), tr("Artist")];
                let index = display
                    .iter()
                    .position(|d| *d == config.display)
                    .unwrap_or(0);
                if let Some(i) = choice(
                    ui,
                    tr("Status Line"),
                    tr("What appears beside your name in Discord."),
                    index,
                    &labels,
                ) {
                    changed.display = display[i];
                }
                let pause = [
                    DiscordPause::Hide,
                    DiscordPause::Brief,
                    DiscordPause::Extended,
                ];
                let labels = [
                    tr("Hide"),
                    &fill("{0} seconds", &[&30]),
                    &fill("{0} minutes", &[&5]),
                ];
                let index = pause.iter().position(|p| *p == config.paused).unwrap_or(0);
                if let Some(i) = choice(
                    ui,
                    tr("When Paused"),
                    tr("How long a paused song stays on your profile."),
                    index,
                    &labels,
                ) {
                    changed.paused = pause[i];
                }
                if switch(
                    ui,
                    tr("Album Cover"),
                    tr("Share public album artwork and the album title."),
                    config.artwork,
                ) {
                    changed.artwork = !config.artwork;
                }
                if switch(
                    ui,
                    tr("Playback Progress"),
                    tr("Show elapsed and remaining time."),
                    config.progress,
                ) {
                    changed.progress = !config.progress;
                }
                if switch(
                    ui,
                    tr("Listen on Apple Music"),
                    tr("Add a button for songs with a public Apple Music link."),
                    config.link,
                ) {
                    changed.link = !config.link;
                }
            }
            if changed != *config {
                self.send(Message::SetDiscord(changed));
            }
        });
    }
}
