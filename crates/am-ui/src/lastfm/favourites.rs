//! Love only the song the listener just favourited or actually heard.
//! Never walk a playlist or import existing favourites into Last.fm.

use am_core::{Id, Track};
use futures_util::{stream, StreamExt};
use tokio::sync::oneshot;

use super::{Action, LastFm, Song};
use crate::{App, Message, Task};

pub(super) struct PendingFavourite {
    id: u64,
    pub(super) track: Id,
    play: Option<u64>,
}

fn apple_song(id: &str) -> bool {
    (!id.is_empty() && id.bytes().all(|c| c.is_ascii_digit()))
        || id
            .strip_prefix("i.")
            .is_some_and(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_alphanumeric()))
}

pub(super) async fn local_tags(catalog: am_catalog::Catalog, row: i64) -> Option<Song> {
    let path = catalog.local_path(row).await.ok()?;
    let tags = tokio::task::spawn_blocking(move || am_meta::read_tags(&path))
        .await
        .ok()?
        .ok()?;
    Song::tagged(tags)
}

impl LastFm {
    pub(super) fn explicit_rating(&mut self) {
        // A late automatic lookup must never reverse an explicit Unlove.
        self.play.love_checked = true;
        self.play.rating_read = None;
        self.pending_favourites
            .retain(|p| p.play != Some(self.generation));
    }

    pub(super) fn favourite_ticket(
        &mut self,
        track: &Track,
        favourite: bool,
        current: bool,
    ) -> Option<u64> {
        if !self.sharing() || !self.profile.as_ref()?.sync_favourites || track.info.unavailable {
            return None;
        }
        if current {
            self.explicit_rating();
        }
        self.pending_favourites.retain(|p| p.track != track.id);
        // Removing the Apple heart never removes a Last.fm love.
        if !favourite || self.pending_favourites.len() >= 32 {
            return None;
        }
        let id = track.id.as_str();
        let profile = self.profile.as_ref()?;
        if am_catalog::is_local(id) {
            if !profile.local || am_catalog::local_row(id).is_none() {
                return None;
            }
        } else if !apple_song(id) || profile.excludes(&Song::catalogue(track)?) {
            return None;
        }
        self.sequence = self.sequence.wrapping_add(1);
        let id = self.sequence;
        self.pending_favourites.push_back(PendingFavourite {
            id,
            track: track.id.clone(),
            play: current.then_some(self.generation),
        });
        Some(id)
    }

    pub(super) fn favourite_done(&mut self, id: u64, song: Option<Song>) {
        let Some(index) = self.pending_favourites.iter().position(|p| p.id == id) else {
            return;
        };
        self.pending_favourites.remove(index);
        if let Some(song) = song {
            self.queue_rating(song, true, true);
        }
    }

    pub(super) fn played_favourite(&mut self, id: u64, favourite: bool) {
        if self
            .play
            .rating_read
            .as_ref()
            .is_none_or(|(pending, _)| *pending != id)
        {
            return;
        }
        self.play.rating_read = None;
        if favourite && !self.play.excluded {
            if let Some(song) = self.play.song.clone() {
                self.queue_rating(song, true, true);
            }
        }
    }
}

impl App {
    /// Preserve the ordinary task when sync is off. When it is on, report
    /// the existing result first, then acknowledge only a successful write.
    pub(crate) fn follow_favourite<T, E, F>(
        &mut self,
        track: Box<Track>,
        favourite: bool,
        write: impl FnOnce(Box<Track>) -> F,
        completed: impl FnOnce(Result<T, E>) -> Message + Send + 'static,
    ) -> Task<Message>
    where
        F: std::future::Future<Output = Result<T, E>> + Send + 'static,
        T: Send + 'static,
        E: Send + 'static,
    {
        let current = self.now.as_ref().is_some_and(|t| t.id == track.id);
        let Some(id) = self.lastfm.favourite_ticket(&track, favourite, current) else {
            return Task::perform(write(track), completed);
        };
        let local = am_catalog::local_row(track.id.as_str())
            .map(|row| (self.services.catalog.clone_refs(), row));
        let song = Song::catalogue(&track);
        let write = write(track);
        let messages = stream::once(async move {
            let result = write.await;
            let success = result.is_ok();
            stream::iter([completed(result)]).chain(stream::once(async move {
                let song = if !success {
                    None
                } else if let Some((catalog, row)) = local {
                    local_tags(catalog, row).await
                } else {
                    song
                };
                Message::LastFm(Action::FavouriteDone(id, song))
            }))
        });
        Task::stream(messages.flatten())
    }

    /// Called once after two seconds of actual progress, never on skips,
    /// restored offsets or every tick. The merged IDs cover local/cloud twins.
    pub(super) fn check_played_favourite(&mut self) -> Option<Task<Message>> {
        let service = &mut self.lastfm;
        service.play.love_checked = true;
        let track = self.now.as_ref()?;
        let song = service.play.song.as_ref()?;
        if track.info.unavailable
            || (!song.local && !apple_song(track.id.as_str()))
            || service
                .pending_favourites
                .iter()
                .any(|p| p.track == track.id)
        {
            return None;
        }
        if track.is_favourite || self.favourite_ids.contains(track.id.as_str()) {
            service.queue_rating(song.clone(), true, true);
            return None;
        }
        if song.local || self.account_favourites.is_some() {
            return None;
        }
        // Before the Favourites screen has ever loaded, ask the signed-in
        // Apple client about this exact ID only. No playlist or history read.
        let client = self.services.apple.read().clone()?;
        let track_id = track.id.0.clone();
        let (cancel, cancelled) = oneshot::channel();
        service.sequence = service.sequence.wrapping_add(1);
        let id = service.sequence;
        service.play.rating_read = Some((id, cancel));
        Some(Task::perform(
            async move {
                tokio::select! {
                    biased;
                    _ = cancelled => false,
                    result = client.song_ratings(std::slice::from_ref(&track_id)) => {
                        result.is_ok_and(|body| positive_rating(&body, &track_id))
                    }
                }
            },
            move |favourite| Message::LastFm(Action::PlayedFavourite(id, favourite)),
        ))
    }
}

pub(super) fn positive_rating(body: &serde_json::Value, id: &str) -> bool {
    body["data"].as_array().into_iter().flatten().any(|rating| {
        rating["id"].as_str() == Some(id) && rating["attributes"]["value"].as_i64() == Some(1)
    })
}
