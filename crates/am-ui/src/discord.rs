//! Optional Discord Rich Presence. Only the desktop dispatcher owns an IPC
//! connection, so the status also follows playback with the window minimised.
mod ipc;
#[cfg(test)]
mod tests;

use std::time::{Duration, Instant};

use am_audio::Transport;
use am_config::{DiscordConfig, DiscordDisplay, DiscordPause};
use am_core::Track;
use serde_json::{json, Value};
use tokio::sync::mpsc::UnboundedSender;

use crate::lang::tr;
use crate::{App, Message};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Status {
    #[default]
    Waiting,
    Ready,
    Sharing,
    Rejected,
}

pub(crate) fn application_id(config: &DiscordConfig) -> &str {
    if config.application_id.is_empty() {
        option_env!("AM_DISCORD_APPLICATION_ID")
            .unwrap_or_default()
            .trim()
    } else {
        config.application_id.trim()
    }
}

pub(crate) fn valid_id(id: &str) -> bool {
    (17..=20).contains(&id.len())
        && !id.starts_with('0')
        && id.bytes().all(|b| b.is_ascii_digit())
        && id.parse::<u64>().is_ok()
}

/// Never pass through a file path, a signed account image or a custom host.
fn public_cover(track: &Track) -> Option<String> {
    let image = track.artwork.as_ref()?.sized(512);
    let url = reqwest::Url::parse(&image).ok()?;
    let public = url.scheme() == "https"
        && url.host_str()?.ends_with(".mzstatic.com")
        && url.path().starts_with("/image/thumb/")
        && url.query().is_none()
        && url.fragment().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && url.as_str().len() <= 256;
    public.then(|| url.into())
}

fn field(text: &str) -> String {
    text.trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(128)
        .collect()
}

fn activity(
    track: &Track,
    settings: &DiscordConfig,
    storefront: &str,
    paused: bool,
    times: Option<(i64, i64)>,
) -> Value {
    let display = match settings.display {
        DiscordDisplay::App => 0,
        DiscordDisplay::Artist => 1,
        DiscordDisplay::Song => 2,
    };
    let artist = if paused {
        format!("{} · {}", tr("Paused"), track.artist)
    } else {
        track.artist.clone()
    };
    let mut result = json!({
        "type": 2,
        "status_display_type": display,
        "details": field(&track.title),
        "state": field(&artist),
    });
    if settings.progress && !paused {
        if let Some((start, end)) = times {
            result["timestamps"] = json!({"start": start, "end": end});
        }
    }
    if settings.artwork {
        if let Some(image) = public_cover(track) {
            result["assets"] = json!({"large_image": image});
            if !track.album.trim().is_empty() {
                result["assets"]["large_text"] = json!(field(&track.album));
            }
        }
    }
    let id = track.id.as_str();
    if settings.link && !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()) {
        let country = am_core::Storefront::new(storefront).0;
        let url = format!("https://music.apple.com/{country}/song/{id}");
        result["buttons"] = json!([{"label": tr("Listen on Apple Music"), "url": url}]);
    }
    result
}

#[derive(Default)]
pub(crate) struct Presence {
    worker: Option<ipc::Worker>,
    clock: Clock,
    // Compare borrowed metadata first. No JSON, artwork URL expansion or
    // socket writes while an ordinary track advances.
    sent: Option<Displayed>,
}

#[derive(PartialEq)]
struct Displayed {
    track: Track,
    paused: bool,
    times: Option<(i64, i64)>,
    settings: DiscordConfig,
    country: String,
}

#[derive(Default)]
struct Clock {
    song: String,
    paused_at: Option<Instant>,
    times: Option<(i64, i64)>,
}

impl Clock {
    /// Only a song that has actually played in this session may stay visible
    /// on pause. Restoring a paused queue at launch does not publish it.
    fn visible(&mut self, id: &str, playing: bool, paused: DiscordPause, now: Instant) -> bool {
        if self.song != id {
            *self = Self::default();
        }
        if playing {
            if self.song.is_empty() {
                self.song = id.to_owned();
            }
            if self.paused_at.take().is_some() {
                self.times = None;
            }
            return true;
        }
        if self.song.is_empty() {
            return false;
        }
        let age = now.saturating_duration_since(*self.paused_at.get_or_insert(now));
        match paused {
            DiscordPause::Hide => false,
            DiscordPause::Brief => age < Duration::from_secs(30),
            DiscordPause::Extended => age < Duration::from_secs(300),
        }
    }

    /// Keep the same start/end during ordinary progress. Seek and speed
    /// changes move the timestamps instead of publishing a clock every tick.
    fn timeline(&mut self, pos: u64, length: u64, speed: f32, now: i64) -> Option<(i64, i64)> {
        if pos >= length || !speed.is_finite() || speed <= 0.0 {
            self.times = None;
            return None;
        }
        let scaled = |ms: u64| (ms as f64 / f64::from(speed)).round() as i64;
        let start = now.saturating_sub(scaled(pos));
        let end = now.saturating_add(scaled(length - pos));
        if self
            .times
            .is_none_or(|(a, b)| a.abs_diff(start) >= 1_500 || b.abs_diff(end) >= 1_500)
        {
            self.times = Some((start, end));
        }
        self.times
    }
}

impl Presence {
    pub(crate) fn sync(&mut self, app: &App, input: &UnboundedSender<Message>) {
        let config = app.services.config.lock();
        let settings = &config.discord;
        if !settings.enabled || !valid_id(application_id(settings)) {
            if self.worker.is_some() {
                *self = Self::default();
            }
            return;
        }
        let id = application_id(settings);
        if self.worker.as_ref().is_none_or(|worker| worker.id != id) {
            self.clock = Clock::default();
            self.sent = None;
            self.worker = Some(ipc::Worker::new(id, input.clone()));
        }
        let paused = settings.paused;
        let progress = settings.progress;
        drop(config);

        let Some(worker) = &self.worker else { return };
        let Some(track) = eligible(app) else {
            self.clock = Clock::default();
            if self.sent.take().is_some() {
                worker.publish(None);
            }
            return;
        };
        let playing = app.transport == Transport::Playing;
        if !self
            .clock
            .visible(track.id.as_str(), playing, paused, Instant::now())
        {
            if self.sent.take().is_some() {
                worker.publish(None);
            }
            return;
        }
        let times = if playing && progress {
            let speed = if app.path.caps.is_some_and(|caps| caps.exclusive) {
                1.0
            } else {
                app.effect().speed
            };
            self.clock.timeline(
                app.position_ms,
                app.duration_ms().unwrap_or(0),
                speed,
                chrono::Utc::now().timestamp_millis(),
            )
        } else {
            None
        };
        let config = app.services.config.lock();
        let country = app.services.storefront.lock();
        if self.sent.as_ref().is_some_and(|last| {
            last.paused != playing
                && last.times == times
                && last.settings == config.discord
                && last.country == country.0
                && &last.track == track
        }) {
            return;
        }
        worker.publish(Some(activity(
            track,
            &config.discord,
            &country.0,
            !playing,
            times,
        )));
        self.sent = Some(Displayed {
            track: track.clone(),
            settings: config.discord.clone(),
            paused: !playing,
            times,
            country: country.0.clone(),
        });
    }

    pub(crate) async fn shutdown(self) {
        if let Some(worker) = self.worker {
            worker.shutdown().await;
        }
    }
}

/// Do not send restored cursors, local files, broadcast streams or video
/// metadata. A selected song is not proof of playback until the deck opens.
fn eligible(app: &App) -> Option<&Track> {
    let track = app.now.as_ref()?;
    if app.library_link.blocked()
        || app.services.apple.read().is_none()
        || app.video.open.is_some()
        || app.pending_restore.is_some()
        || app.path.source.is_none()
        || !matches!(app.transport, Transport::Playing | Transport::Paused)
        || (app.transport == Transport::Playing && app.position_ms == 0)
        || app.on_radio()
        || am_catalog::is_local(track.id.as_str())
        || track.title.trim().is_empty()
        || track.artist.trim().is_empty()
    {
        return None;
    }
    Some(track)
}
