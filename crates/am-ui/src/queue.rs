//! Play order: shuffle, repeat and moving through the queue.

use am_core::Track;
use rand::seq::SliceRandom;
use rand::Rng;

use crate::{App, Message, Repeat, Task};

impl Repeat {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Off => "Non ripetere",
            Self::All => "Ripeti tutto",
            Self::One => "Ripeti brano",
        }
    }
}

/// How much station history remains available through Previous without
/// growing an open-ended station queue forever.
const STATION_HISTORY: usize = 32;

/// `tracks` in random order, beginning with the one at `start`.
fn shuffled_from(mut tracks: Vec<Track>, start: usize) -> Vec<Track> {
    if start < tracks.len() {
        tracks.swap(0, start);
        tracks[1..].shuffle(&mut rand::thread_rng());
    }
    tracks
}

/// The index after `index`, wrapping when the whole queue repeats.
fn following(index: usize, len: usize, repeat: Repeat) -> Option<usize> {
    if index + 1 < len {
        Some(index + 1)
    } else if repeat == Repeat::All && len > 0 {
        Some(0)
    } else {
        None
    }
}

impl App {
    /// Replaces the queue and starts the track at `start`.
    pub(crate) fn play_tracks(&mut self, tracks: Vec<Track>, start: usize) -> Task<Message> {
        if tracks.is_empty() {
            return Task::none();
        }
        let start = start.min(tracks.len() - 1);
        self.skipped = 0;
        // A normal playlist or album replaces the station continuation.
        self.station = None;
        if self.shuffle {
            self.unshuffled = Some(tracks.clone());
            self.queue = shuffled_from(tracks, start);
            self.queue_index = 0;
        } else {
            self.unshuffled = None;
            self.queue = tracks;
            self.queue_index = start;
        }
        let track = self.queue[self.queue_index].clone();
        self.play(track)
    }

    /// Turns shuffle on and plays `tracks`, beginning anywhere.
    pub(crate) fn play_shuffled(&mut self, tracks: Vec<Track>) -> Task<Message> {
        if tracks.is_empty() {
            return Task::none();
        }
        self.shuffle = true;
        let start = rand::thread_rng().gen_range(0..tracks.len());
        self.play_tracks(tracks, start)
    }

    pub(crate) fn enqueue(&mut self, tracks: Vec<Track>) {
        if let Some(original) = self.unshuffled.as_mut() {
            original.extend(tracks.iter().cloned());
        }
        self.queue.extend(tracks);
    }

    /// Inserts immediately after the current track, so it is the next one to
    /// play. The original order is updated too when shuffle is on.
    pub(crate) fn enqueue_first(&mut self, track: Track) {
        let current = self.queue.get(self.queue_index).map(|track| track.id.0.clone());
        let at = if self.queue.is_empty() {
            0
        } else {
            (self.queue_index + 1).min(self.queue.len())
        };
        self.queue.insert(at, track.clone());
        if let Some(original) = self.unshuffled.as_mut() {
            let original_at = current
                .as_ref()
                .and_then(|id| original.iter().position(|track| track.id.0 == *id))
                .map_or(original.len(), |index| index + 1);
            original.insert(original_at, track);
        }
    }

    /// Inserts at a random upcoming position rather than always at the end.
    pub(crate) fn enqueue_random(&mut self, track: Track) {
        let current = self.queue.get(self.queue_index).map(|track| track.id.0.clone());
        let at = if self.queue.is_empty() {
            0
        } else {
            let first = self.queue_index + 1;
            if first >= self.queue.len() {
                self.queue.len()
            } else {
                rand::thread_rng().gen_range(first..=self.queue.len())
            }
        };
        self.queue.insert(at, track.clone());
        if let Some(original) = self.unshuffled.as_mut() {
            let first = current
                .as_ref()
                .and_then(|id| original.iter().position(|track| track.id.0 == *id))
                .map_or(0, |index| index + 1);
            let original_at = if first >= original.len() {
                original.len()
            } else {
                rand::thread_rng().gen_range(first..=original.len())
            };
            original.insert(original_at, track);
        }
    }

    /// Removes one upcoming occurrence without changing the current track.
    pub(crate) fn remove_upcoming(&mut self, id: &str) -> bool {
        let Some(index) = self
            .queue
            .iter()
            .enumerate()
            .skip(self.queue_index + 1)
            .find(|(_, track)| track.id.0 == id)
            .map(|(index, _)| index)
        else {
            return false;
        };
        self.queue.remove(index);
        if let Some(original) = self.unshuffled.as_mut() {
            if let Some(index) = original.iter().position(|track| track.id.0 == id) {
                original.remove(index);
            }
        }
        true
    }

    /// Shuffles what is still to come, or puts the queue back in order.
    pub(crate) fn toggle_shuffle(&mut self) {
        self.shuffle = !self.shuffle;
        if self.shuffle {
            if !self.queue.is_empty() {
                self.unshuffled = Some(self.queue.clone());
                let upcoming = (self.queue_index + 1).min(self.queue.len());
                self.queue[upcoming..].shuffle(&mut rand::thread_rng());
            }
        } else if let Some(original) = self.unshuffled.take() {
            let current = self.queue.get(self.queue_index).map(|track| &track.id);
            self.queue_index = original
                .iter()
                .position(|track| Some(&track.id) == current)
                .unwrap_or(0);
            self.queue = original;
        }
    }

    /// Drops only station history that is already behind the current track.
    /// Upcoming tracks, including tracks added by the user, are untouched.
    pub(crate) fn prune_station_history(&mut self) {
        if self.station.is_none() {
            return;
        }
        let remove = self.queue_index.saturating_sub(STATION_HISTORY);
        if remove == 0 || remove >= self.queue.len() {
            return;
        }
        let removed: Vec<Track> = self.queue.drain(..remove).collect();
        if let Some(original) = self.unshuffled.as_mut() {
            // Shuffle keeps a second copy in its original order. Remove one
            // matching occurrence for each historical row, including duplicates.
            for track in removed {
                if let Some(at) = original
                    .iter()
                    .position(|candidate| candidate.id == track.id)
                {
                    original.remove(at);
                }
            }
        }
        self.queue_index -= remove;
    }

    /// Moves to the next track, if the queue has one.
    pub(crate) fn advance(&mut self) -> Option<Track> {
        self.queue_index = following(self.queue_index, self.queue.len(), self.repeat)?;
        self.queue.get(self.queue_index).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(index: usize) -> Track {
        Track {
            id: am_core::Id::new(index.to_string()),
            title: index.to_string(),
            artist: String::new(),
            album: String::new(),
            album_id: None,
            artist_id: None,
            artwork: None,
            duration_ms: None,
            disc_number: None,
            track_number: None,
            qualities: Vec::new(),
            has_lyrics: false,
            is_favourite: false,
            info: Default::default(),
        }
    }

    #[test]
    fn shuffle_starts_at_the_chosen_track_and_keeps_every_track() {
        let tracks: Vec<_> = (0..20).map(track).collect();
        let shuffled = shuffled_from(tracks.clone(), 7);
        assert_eq!(shuffled[0], tracks[7]);
        assert_ne!(shuffled, tracks);
        let mut ids: Vec<usize> = shuffled
            .iter()
            .map(|t| t.title.parse().expect("number"))
            .collect();
        ids.sort_unstable();
        assert_eq!(ids, (0..20).collect::<Vec<_>>());
    }

    #[test]
    fn only_repeat_all_wraps_around() {
        assert_eq!(following(0, 3, Repeat::Off), Some(1));
        assert_eq!(following(2, 3, Repeat::Off), None);
        assert_eq!(following(2, 3, Repeat::All), Some(0));
        assert_eq!(following(0, 0, Repeat::All), None);
    }
}
