//! Loading the Home shelves and starting a station from one of them.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use am_applemusic::browse::BrowseBlock;
use am_applemusic::home::{HomeSection, StationPage};

use crate::{App, Message, StationPlayback, Task};

/// Shelves older than this are asked for again when Home is opened.
const STALE: Duration = Duration::from_secs(10 * 60);

#[derive(Default)]
pub(crate) struct Home {
    pub sections: Vec<HomeSection>,
    pub loading: bool,
    /// First card shown, per shelf position.
    pub pages: HashMap<usize, usize>,
    loaded_at: Option<Instant>,
    /// The "Esplora" page, kept here so a sign-out clears it too.
    pub browse: Vec<BrowseBlock>,
    pub browse_loading: bool,
    browse_loaded_at: Option<Instant>,
}

impl App {
    pub(crate) fn load_home(&mut self) -> Task<Message> {
        let fresh = self.home.loaded_at.is_some_and(|at| at.elapsed() < STALE);
        if self.home.loading || fresh || !self.services.catalog.has_apple() {
            return Task::none();
        }
        self.home.loading = true;
        let catalog = self.services.catalog.clone_refs();
        Task::perform(
            async move { catalog.apple_home().await.map_err(|e| e.to_string()) },
            Message::HomeLoaded,
        )
    }

    pub(crate) fn home_loaded(&mut self, result: Result<Vec<HomeSection>, String>) {
        // A sign-out while the request was in flight leaves nothing to show.
        if !std::mem::take(&mut self.home.loading) {
            return;
        }
        match result {
            Ok(sections) => {
                self.home.sections = sections;
                self.home.pages.clear();
                self.home.loaded_at = Some(Instant::now());
            }
            // The shelves already on screen, or the local page, stay.
            Err(error) => tracing::warn!(%error, "caricamento della Home fallito"),
        }
    }

    pub(crate) fn load_browse(&mut self) -> Task<Message> {
        let fresh = self
            .home
            .browse_loaded_at
            .is_some_and(|at| at.elapsed() < STALE);
        if self.home.browse_loading || fresh || !self.services.catalog.has_apple() {
            return Task::none();
        }
        self.home.browse_loading = true;
        let catalog = self.services.catalog.clone_refs();
        Task::perform(
            async move { catalog.apple_browse().await.map_err(|e| e.to_string()) },
            Message::BrowseLoaded,
        )
    }

    pub(crate) fn browse_loaded(&mut self, result: Result<Vec<BrowseBlock>, String>) {
        if !std::mem::take(&mut self.home.browse_loading) {
            return;
        }
        match result {
            Ok(blocks) => {
                self.home.browse = blocks;
                self.home.browse_loaded_at = Some(Instant::now());
            }
            Err(error) => tracing::warn!(%error, "caricamento di Esplora fallito"),
        }
    }

    pub(crate) fn play_station(&mut self, id: String) -> Task<Message> {
        self.station_generation += 1;
        let generation = self.station_generation;
        self.station = Some(StationPlayback {
            id: id.clone(),
            next: None,
            generation,
            loading: true,
            ready: false,
            play_when_loaded: false,
        });
        let catalog = self.services.catalog.clone_refs();
        let result_id = id.clone();
        Task::perform(
            async move {
                catalog
                    .apple_station_page(&id, None)
                    .await
                    .map_err(|e| e.to_string())
            },
            move |result| Message::StationLoaded {
                id: result_id,
                generation,
                result,
            },
        )
    }

    /// Whether the end of this queue should trigger a station request instead
    /// of wrapping a Repeat::All queue back to its first track.
    pub(crate) fn should_refill_station(&self) -> bool {
        self.queue_index + 1 >= self.queue.len()
            && self.station.as_ref().is_some_and(|station| {
                station.ready && (station.loading || station.next.is_some())
            })
    }

    /// Requests the next station page only when the queue has no following
    /// track. A second request while one is running just remembers to play it.
    pub(crate) fn refill_station(&mut self) -> Task<Message> {
        let Some(station) = self.station.as_mut() else {
            return Task::none();
        };
        if station.loading {
            if station.ready {
                station.play_when_loaded = true;
            }
            return Task::none();
        }
        let Some(next) = station.next.clone() else {
            station.play_when_loaded = false;
            self.transport = am_audio::Transport::Ended;
            return Task::none();
        };
        station.loading = true;
        station.play_when_loaded = true;
        let generation = station.generation;
        let id = station.id.clone();
        let catalog = self.services.catalog.clone_refs();
        let request_id = id.clone();
        let result_id = id;
        self.status = Some("Carico altri brani della stazione…".to_string());
        Task::perform(
            async move {
                catalog
                    .apple_station_page(&request_id, Some(&next))
                    .await
                    .map_err(|e| e.to_string())
            },
            move |result| Message::StationLoaded {
                id: result_id,
                generation,
                result,
            },
        )
    }

    pub(crate) fn station_loaded(
        &mut self,
        id: String,
        generation: u64,
        result: Result<StationPage, String>,
    ) -> Task<Message> {
        if self.station_generation != generation
            || self.station.as_ref().map_or(true, |station| {
                station.id != id || station.generation != generation
            })
        {
            return Task::none();
        }
        let Some(mut station) = self.station.clone() else {
            return Task::none();
        };
        let refill = station.ready && station.play_when_loaded;
        let previous_next = station.next.clone();
        match result {
            Ok(page) => {
                station.loading = false;
                station.ready = true;
                let StationPage { tracks, next } = page;
                // A proxy or a malformed response can return the same link
                // forever. Keep the tracks, but do not request it again.
                let repeated = refill && next.is_some() && next == previous_next;
                station.next = if repeated { None } else { next };
                if tracks.is_empty() {
                    if refill && station.next.is_some() {
                        self.station = Some(station);
                        return self.refill_station();
                    }
                    self.station = None;
                    self.transport = am_audio::Transport::Ended;
                    self.error = Some(
                        if refill {
                            "La stazione non ha altri brani."
                        } else {
                            "La stazione non ha brani da riprodurre."
                        }
                        .to_string(),
                    );
                    return Task::none();
                }
                if refill {
                    let start = self.queue.len();
                    self.enqueue(tracks);
                    self.station = Some(station);
                    self.queue_index = start;
                    return self.play(self.queue[start].clone());
                }
                // play_tracks is also used by ordinary playlists, so restore
                // the station state immediately after it replaces the queue.
                let task = self.play_tracks(tracks, 0);
                self.station = Some(station);
                task
            }
            Err(error) => {
                if refill {
                    station.loading = false;
                    station.play_when_loaded = false;
                    self.station = Some(station);
                    self.transport = am_audio::Transport::Ended;
                } else {
                    self.station = None;
                }
                self.error = Some(error);
                Task::none()
            }
        }
    }
}
