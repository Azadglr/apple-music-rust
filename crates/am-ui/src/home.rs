//! Loading the Home shelves and starting a station from one of them.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use am_applemusic::browse::BrowseBlock;
use am_applemusic::home::{HomeSection, StationPage};
use am_core::Track;

use crate::{App, ContinuationSource, Message, PlaylistContinuation, StationPlayback, Task};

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
        tracing::info!(station_id = %id, "avvio stazione");
        self.station_generation += 1;
        let generation = self.station_generation;
        self.station = Some(StationPlayback {
            id: id.clone(),
            next: None,
            generation,
            loading: true,
            ready: false,
            play_when_loaded: false,
            source: ContinuationSource::Station,
            last_page_ids: None,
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

    /// Builds the playlist-page URL when Apple omits the optional `next` link
    /// from a generated station response.
    fn playlist_offset_url(&self, id: &str, offset: usize) -> String {
        if id.starts_with("p.") {
            format!("/v1/me/library/playlists/{id}/tracks?offset={offset}")
        } else {
            let storefront = self.services.storefront.lock().0.clone();
            format!(
                "/v1/catalog/{storefront}/playlists/{id}/tracks?offset={offset}&limit[tracks]=100"
            )
        }
    }

    /// The open Home playlist can be Apple's generated station represented as
    /// a playlist resource. Ordinary playlists keep their old end-of-queue
    /// behaviour.
    pub(crate) fn playlist_continuation(&self) -> Option<PlaylistContinuation> {
        let id = match &self.screen {
            crate::Screen::Playlist(id)
                if self.detail_owner.as_deref() == Some(id.as_str()) =>
            {
                id.clone()
            }
            _ => return None,
        };
        let generated_station = crate::is_generated_station_title(&self.detail_title);
        if !self.detail_from_home && !generated_station {
            return None;
        }
        let next = match self.detail_next.clone() {
            Some(next) => next,
            None if generated_station => {
                self.playlist_offset_url(&id, self.detail_tracks.len())
            }
            None => return None,
        };
        Some(PlaylistContinuation {
            personal: id.starts_with("p."),
            id,
            next,
            last_page_ids: self
                .detail_tracks
                .iter()
                .map(|track| track.id.0.clone())
                .collect(),
        })
    }

    /// Returns the active station when `tracks` is exactly the queue that the
    /// station is currently playing. A row click in Queue sends that complete
    /// queue back through `PlayTracks`; it is not a request to start an ordinary
    /// playlist and must not discard the station continuation.
    pub(crate) fn station_queue_replay(&self, tracks: &[Track]) -> Option<StationPlayback> {
        let station = self.station.clone()?;
        if !station.ready
            || tracks.is_empty()
            || tracks.len() != self.queue.len()
            || !tracks
                .iter()
                .zip(&self.queue)
                .all(|(left, right)| left.id == right.id)
        {
            return None;
        }
        Some(station)
    }

    /// Finds a station-owned track in the current queue. This is used by
    /// “Riproduci ora” without losing the open-ended station source.
    pub(crate) fn station_queue_track(&self, track: &Track) -> Option<usize> {
        self.station
            .as_ref()
            .filter(|station| station.ready)?;
        self.queue
            .iter()
            .position(|queued| queued.id == track.id)
    }

    /// Attaches a playlist continuation after `play_tracks` has replaced the
    /// queue. `play_tracks` deliberately clears the old station first.
    pub(crate) fn finish_playlist_playback(
        &mut self,
        task: Task<Message>,
        continuation: Option<PlaylistContinuation>,
    ) -> Task<Message> {
        let Some(continuation) = continuation else {
            return task;
        };
        if self.queue.is_empty() {
            self.station = None;
            return task;
        }
        self.station_generation += 1;
        let generation = self.station_generation;
        tracing::info!(playlist_id = %continuation.id, "continuation playlist attivo");
        self.station = Some(StationPlayback {
            id: continuation.id,
            next: Some(continuation.next),
            generation,
            loading: false,
            ready: true,
            play_when_loaded: false,
            source: ContinuationSource::Playlist {
                personal: continuation.personal,
            },
            last_page_ids: Some(continuation.last_page_ids),
        });
        task
    }

    /// Whether the end of this queue should trigger a continuation request
    /// instead of wrapping a Repeat::All queue back to its first track.
    pub(crate) fn should_refill_station(&self) -> bool {
        self.queue_index + 1 >= self.queue.len()
            && self.station.as_ref().is_some_and(|station| {
                station.ready && (station.loading || station.next.is_some())
            })
    }

    /// Requests the next page only when the queue has no following track. A
    /// second request while one is running just remembers to play its tracks.
    pub(crate) fn refill_station(&mut self) -> Task<Message> {
        self.request_station_page(true)
    }

    fn request_station_page(&mut self, play_when_loaded: bool) -> Task<Message> {
        let Some(station) = self.station.as_mut() else {
            return Task::none();
        };
        if station.loading {
            if play_when_loaded && station.ready {
                station.play_when_loaded = true;
            }
            return Task::none();
        }
        let Some(next) = station.next.clone() else {
            if play_when_loaded {
                station.play_when_loaded = false;
                self.transport = am_audio::Transport::Ended;
            }
            return Task::none();
        };
        station.loading = true;
        station.play_when_loaded |= play_when_loaded;
        let generation = station.generation;
        let id = station.id.clone();
        let source = station.source.clone();
        let catalog = self.services.catalog.clone_refs();
        let request_id = id.clone();
        let result_id = id;
        if play_when_loaded {
            self.status = Some("Carico altri brani…".to_string());
        }
        let request = async move {
            match source {
                ContinuationSource::Station => catalog
                    .apple_station_page(&request_id, Some(&next))
                    .await
                    .map_err(|e| e.to_string()),
                ContinuationSource::Playlist { personal } => catalog
                    // A single page keeps an open-ended station from downloading
                    // hundreds of tracks ahead of the listener.
                    .apple_playlist_track_block(&next, None, personal)
                    .await
                    .map(|(tracks, next)| StationPage { tracks, next })
                    .map_err(|e| e.to_string()),
            }
        };
        Task::perform(request, move |result| Message::StationLoaded {
            id: result_id,
            generation,
            result,
        })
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
        let initial = !station.ready;
        let refill = station.ready && station.play_when_loaded;
        match result {
            Ok(page) => {
                station.loading = false;
                station.ready = true;
                let StationPage { tracks, next } = page;
                let received = tracks.len();
                let page_ids: Vec<String> = tracks
                    .iter()
                    .map(|track| track.id.0.clone())
                    .collect();
                let station_source = matches!(station.source, ContinuationSource::Station);
                // A repeated playlist URL is harmless only when it returned new
                // tracks. An identical page must not be enqueued forever.
                let repeated_page = !station_source
                    && !tracks.is_empty()
                    && station
                        .last_page_ids
                        .as_ref()
                        .is_some_and(|previous| previous == &page_ids);
                if !station_source && !tracks.is_empty() {
                    station.last_page_ids = Some(page_ids);
                }
                if station_source {
                    // MusicKit's next-tracks action is a stateful POST. The
                    // response link can be identical on every batch.
                    station.next = (!tracks.is_empty())
                        .then(|| format!("/v1/me/stations/next-tracks/{id}"));
                } else {
                    station.next = if repeated_page { None } else { next };
                }
                tracing::info!(
                    station_id = %id,
                    initial,
                    refill,
                    count = received,
                    repeated_page,
                    has_next = station.next.is_some(),
                    "pagina della fonte caricata"
                );
                if tracks.is_empty() || repeated_page {
                    if initial || refill {
                        self.station = None;
                        self.transport = am_audio::Transport::Ended;
                        self.error = Some(
                            if refill {
                                "La fonte non ha altri brani."
                            } else {
                                "La fonte non ha brani da riprodurre."
                            }
                            .to_string(),
                        );
                    }
                    return Task::none();
                }
                if initial {
                    // play_tracks is also used by ordinary playlists, so restore
                    // the continuation immediately after it replaces the queue.
                    let task = self.play_tracks(tracks, 0);
                    self.station = Some(station);
                    return task;
                }
                if refill {
                    let start = self.queue.len();
                    self.enqueue(tracks);
                    station.play_when_loaded = false;
                    self.station = Some(station);
                    self.queue_index = start;
                    let next_track = self.queue[start].clone();
                    return self.play(next_track);
                }
                // There is no background prefetch: a late, unsolicited page
                // must not modify the active queue.
                self.station = Some(station);
                Task::none()
            }
            Err(error) => {
                if initial {
                    self.station = None;
                } else {
                    station.loading = false;
                    station.play_when_loaded = false;
                    self.station = Some(station);
                    if refill {
                        self.transport = am_audio::Transport::Ended;
                    }
                }
                self.error = Some(error);
                Task::none()
            }
        }
    }
}
