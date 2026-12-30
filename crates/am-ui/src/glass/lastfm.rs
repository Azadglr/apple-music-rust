//! Last.fm in Settings. The API fields exist only while setting up a
//! personal registration, and never pass through the general settings file.

use rust_glass::prelude::*;

use super::settings::{button, group, row, switch};
use super::{Confirm, GlassApp};
use crate::lang::{fill, tr};
use crate::lastfm::{link, Action, Keys, LastFm, Profile};
use crate::{App, Message};

fn buttons(ui: &mut Ui, title: &str, text: &str, labels: [&str; 2]) -> Option<usize> {
    row(ui, title, text, 264.0, |ui, width| {
        ui.row_in_rect("lastfm-buttons", ui.max_rect, |ui| {
            ui.spacing = 8.0;
            let mut clicked = None;
            for (i, label) in labels.iter().enumerate() {
                let control = Button::new(label).width((width - 8.0) / 2.0);
                let control = if i == 1 && labels[0] == tr("Cancel") && ui.ctx.theme.dark {
                    control.prominent()
                } else {
                    control
                };
                if ui.add(control).clicked() {
                    clicked = Some(i);
                }
            }
            clicked
        })
    })
}

impl GlassApp {
    pub(super) fn lastfm_settings(&mut self, ui: &mut Ui, app: &App) {
        let service = &app.lastfm;
        let notice = service.notice();
        group(ui, "Last.fm", |ui| {
            if service.storage_failed() {
                self.lastfm_form = None;
                match buttons(
                    ui,
                    tr("Account"),
                    notice.unwrap_or_default(),
                    [tr("Try Again"), tr("Disconnect")],
                ) {
                    Some(0) => self.send(Message::LastFm(Action::Retry)),
                    Some(_) => self.confirm = Some(Confirm::LastFm(Action::Disconnect)),
                    None => {}
                }
            } else if service.authorizing() {
                self.lastfm_form = None;
                let title = tr("Connect to Last.fm");
                if service.can_finish() {
                    let text = tr("Approve access in your browser, then return here.");
                    if button(ui, tr("Waiting for Approval"), text, tr("Open Browser")) {
                        self.send(Message::LastFm(Action::OpenApproval));
                    }
                    match buttons(
                        ui,
                        title,
                        notice.unwrap_or_default(),
                        [tr("Cancel"), tr("Finish")],
                    ) {
                        Some(0) => self.send(Message::LastFm(Action::Cancel)),
                        Some(_) => self.send(Message::LastFm(Action::Finish)),
                        None => {}
                    }
                } else if button(ui, title, tr("Connecting…"), tr("Cancel")) {
                    self.send(Message::LastFm(Action::Cancel));
                }
            } else if self.lastfm_form.is_some()
                && !service.profile.as_ref().is_some_and(Profile::connected)
            {
                self.lastfm_setup(ui, notice);
            } else if let Some(profile) = &service.profile {
                self.lastfm_form = None;
                self.lastfm_account(ui, service, profile, notice);
            } else {
                let keys = Keys::configured();
                let title = tr("Connect to Last.fm");
                let text = notice.unwrap_or_else(|| {
                    tr("Show what you’re playing and save your listening history on Last.fm.")
                });
                let connect = keys.is_some() && !service.needs_keys();
                let label = if connect { tr("Connect") } else { tr("Set Up") };
                if button(ui, title, text, label) {
                    if let Some(keys) = keys.filter(|_| connect) {
                        self.send(Message::LastFm(Action::Connect(keys)));
                    } else {
                        self.lastfm_form = Some(Keys::default());
                    }
                }
            }
        });
    }

    fn lastfm_setup(&mut self, ui: &mut Ui, notice: Option<&str>) {
        let text = tr("Register a desktop app to get your API key and shared secret. Last.fm Pro is required.");
        if button(ui, tr("Personal API Keys"), text, tr("Get API Key")) {
            self.send(Message::OpenLink(
                "https://www.last.fm/api/account/create".into(),
            ));
        }
        let Some(form) = &mut self.lastfm_form else {
            return;
        };
        for (label, value) in [
            (tr("API Key"), &mut form.key),
            (tr("Shared Secret"), &mut form.secret),
        ] {
            let input = row(ui, label, "", 308.0, |ui, width| {
                ui.add(TextEdit::new(value).password().width(width))
            });
            self.text_editing |= input.focused;
            ui.ctx.access_label(input.id, label);
            if input.changed() {
                value.retain(|c| !c.is_whitespace());
            }
        }
        let text = notice.unwrap_or_else(|| {
            tr("Show what you’re playing and save your listening history on Last.fm.")
        });
        match buttons(
            ui,
            tr("Connect to Last.fm"),
            text,
            [tr("Cancel"), tr("Connect")],
        ) {
            Some(0) => {
                self.lastfm_form = None;
                self.send(Message::LastFm(Action::Cancel));
            }
            Some(_) => {
                let keys = form.clone();
                self.send(Message::LastFm(Action::Connect(keys)));
            }
            None => {}
        }
    }

    fn lastfm_account(
        &mut self,
        ui: &mut Ui,
        service: &LastFm,
        profile: &Profile,
        notice: Option<&str>,
    ) {
        let needs_keys = service.needs_keys();
        let connected = profile.connected();
        let title = if connected {
            fill("Connected as {0}", &[&profile.name])
        } else {
            profile.name.clone()
        };
        let text = notice.unwrap_or_else(|| {
            if connected {
                ""
            } else {
                tr("Reconnect to Last.fm to continue.")
            }
        });
        let primary = if connected {
            tr("Profile")
        } else if needs_keys {
            tr("Set Up")
        } else {
            tr("Connect")
        };
        match buttons(ui, &title, text, [primary, tr("Disconnect")]) {
            Some(0) if connected => self.send(Message::OpenLink(link(&["user", &profile.name]))),
            Some(0) if needs_keys => self.lastfm_form = Some(Keys::default()),
            Some(0) => self.send(Message::LastFm(profile.reconnect())),
            Some(_) => self.confirm = Some(Confirm::LastFm(Action::Disconnect)),
            None => {}
        }
        if connected {
            let text = tr("Stop sharing until you resume. Pending scrobbles stay on this device.");
            if switch(ui, tr("Pause Last.fm"), text, profile.private) {
                self.send(Message::LastFm(Action::Privacy));
            }
        }
        if profile.waiting() > 0 {
            let count = fill("Pending scrobbles · {0}", &[&profile.waiting()]);
            if button(ui, &count, &service.pending_status(), tr("Clear")) {
                self.confirm = Some(Confirm::LastFm(Action::ClearPending));
            }
        }
        if !connected || profile.private {
            return;
        }
        let progress = service.progress();
        let text = progress.as_deref().unwrap_or_else(|| tr("Songs over 30 seconds count after half the song or four minutes, whichever comes first."));
        if switch(ui, tr("Scrobble Songs"), text, profile.history) {
            if profile.waiting() == 0 {
                self.send(Message::LastFm(Action::History));
            } else {
                self.confirm = Some(Confirm::LastFm(Action::History));
            }
        }
        let text = tr("Show the current song on your Last.fm profile.");
        if switch(ui, tr("Now Playing"), text, profile.now_playing) {
            self.send(Message::LastFm(Action::NowPlaying));
        }
        let text = tr("Only share songs with a title and artist in their tags.");
        if switch(ui, tr("Include Local Files"), text, profile.local) {
            if profile.has_local() {
                self.confirm = Some(Confirm::LastFm(Action::Local));
            } else {
                self.send(Message::LastFm(Action::Local));
            }
        }
    }
}
