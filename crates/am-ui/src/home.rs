//! Loading the Home shelves and starting a station from one of them.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use am_applemusic::browse::BrowseBlock;
use am_applemusic::home::{HomeSection, StationPage};
use am_core::Track;

use crate::stations::{self, StationDefinition, StationOrigin};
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
        self.play_station_with_hash(id, None)
    }

    fn play_station_with_hash(&mut self, id: String, hash: Option<String>) -> Task<Message> {
        tracing::info!(station_id = %id, "avvio stazione");
        self.station_generation += 1;
        let generation = self.station_generation;
        self.station = Some(StationPlayback {
            id: id.clone(),
            hash,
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

    /// Saves a user-created station before starting it. A failed write does
    /// not leave an in-memory station that would disappear on the next launch.
    pub(crate) fn create_station(&mut self, track: Track) -> Task<Message> {
        if !am_catalog::is_local(track.id.as_str()) {
            return self.create_apple_station(track);
        }
        let definition = StationDefinition::from_track(track);
        let mut updated = self.stations.clone();
        updated.push(definition.clone());
        if let Err(error) = stations::save(&self.services.paths.data_dir, &updated) {
            self.error = Some(format!("Stazione non salvata: {error}"));
            return Task::none();
        }
        self.stations = updated;
        self.error = None;
        self.status = Some(format!("Stazione «{}» creata", definition.name));
        self.play_saved_station(definition.id)
    }

    fn create_apple_station(&mut self, track: Track) -> Task<Message> {
        if self.station_create_pending {
            return Task::none();
        }
        self.station_create_pending = true;
        self.status = Some("Creazione della stazione…".to_string());
        let catalog = self.services.catalog.clone_refs();
        let request_track = track.clone();
        Task::perform(
            async move {
                catalog
                    .apple_station_for_track(&request_track)
                    .await
                    .map_err(|error| error.to_string())
            },
            move |result| Message::StationCreated {
                track: Box::new(track),
                result,
            },
        )
    }

    pub(crate) fn station_created(
        &mut self,
        track: Track,
        result: Result<am_applemusic::home::StationDetails, String>,
    ) -> Task<Message> {
        self.station_create_pending = false;
        let station = match result {
            Ok(station) => station,
            Err(error) => {
                self.error = Some(format!("Stazione non creata: {error}"));
                return Task::none();
            }
        };
        let definition = StationDefinition::from_apple(track, station);
        let id = definition.id.clone();
        let mut updated: Vec<_> = self
            .stations
            .iter()
            .filter(|station| {
                station.apple_id.as_deref() != definition.apple_id.as_deref()
            })
            .cloned()
            .collect();
        updated.push(definition.clone());
        if let Err(error) = stations::save(&self.services.paths.data_dir, &updated) {
            self.error = Some(format!("Stazione creata, ma non salvata localmente: {error}"));
            return Task::none();
        }
        self.stations = updated;
        self.error = None;
        self.status = Some(format!("Stazione «{}» creata sul server", definition.name));
        self.play_saved_station(id)
    }

    /// Routes a persistent definition to the existing Apple station API or to
    /// the local provider, according to the seed origin.
    pub(crate) fn play_saved_station(&mut self, id: String) -> Task<Message> {
        let Some(definition) = self
            .stations
            .iter()
            .find(|station| station.id == id)
            .cloned()
        else {
            self.error = Some("Stazione non trovata.".to_string());
            return Task::none();
        };
        match definition.origin {
            StationOrigin::Apple => {
                if let Some(apple_id) = definition.apple_station_id() {
                    self.play_station_with_hash(apple_id, definition.apple_hash.clone())
                } else {
                    self.error = Some("Seed Apple non valido.".to_string());
                    Task::none()
                }
            }
            StationOrigin::Local => self.play_local_station(definition),
            StationOrigin::Daap => self.play_daap_station(definition),
        }
    }

    pub(crate) fn load_native_stations(&mut self) -> Task<Message> {
        if self.station_native_loading {
            return Task::none();
        }
        self.station_native_loading = true;
        let catalog = self.services.catalog.clone_refs();
        let data_dir = self.services.paths.data_dir.clone();
        Task::perform(
            async move {
                catalog
                    .apple_stations_native(&data_dir)
                    .await
                    .map_err(|error| error.to_string())
            },
            Message::NativeStationsLoaded,
        )
    }

    pub(crate) fn native_stations_loaded(
        &mut self,
        result: Result<Vec<am_cloudsync::daap::PlaylistRef>, String>,
    ) {
        self.station_native_loading = false;
        let playlists = match result {
            Ok(playlists) => playlists,
            Err(error) => {
                tracing::warn!(%error, "lettura delle stazioni DAAP non riuscita");
                return;
            }
        };
        let remote_ids: HashSet<String> = playlists
            .iter()
            .map(|playlist| playlist.id.clone())
            .collect();
        let mut updated: Vec<_> = self
            .stations
            .iter()
            .filter(|station| {
                station.origin != StationOrigin::Daap
                    || station
                        .daap_playlist_id()
                        .is_some_and(|id| remote_ids.contains(id))
            })
            .cloned()
            .collect();
        for playlist in playlists {
            if updated
                .iter()
                .any(|station| station.daap_playlist_id() == Some(playlist.id.as_str()))
            {
                continue;
            }
            updated.push(StationDefinition::from_daap(playlist, None));
        }
        self.stations = updated;
    }

    pub(crate) fn delete_station(&mut self, id: String) -> Task<Message> {
        let Some(definition) = self.stations.iter().find(|station| station.id == id).cloned() else {
            self.error = Some("Stazione non trovata.".to_string());
            return Task::none();
        };
        if definition.origin == StationOrigin::Daap {
            let Some(playlist) = definition.daap_playlist_id().map(str::to_string) else {
                self.error = Some("ID DAAP della stazione mancante.".to_string());
                return Task::none();
            };
            if !self.station_delete_pending.insert(id.clone()) {
                return Task::none();
            }
            self.status = Some(format!("Eliminazione di «{}»…", definition.name));
            let catalog = self.services.catalog.clone_refs();
            let data_dir = self.services.paths.data_dir.clone();
            let result_id = id.clone();
            return Task::perform(
                async move {
                    catalog
                        .delete_apple_station_native(&data_dir, &playlist)
                        .await
                        .map_err(|error| error.to_string())
                },
                move |result| Message::StationDeleted {
                    id: result_id,
                    result,
                },
            );
        }

        let updated: Vec<_> = self
            .stations
            .iter()
            .filter(|station| station.id != id)
            .cloned()
            .collect();
        if let Err(error) = stations::save(&self.services.paths.data_dir, &updated) {
            self.error = Some(format!("Stazione non eliminata: {error}"));
            return Task::none();
        }
        self.stations = updated;
        self.status = Some("Stazione eliminata".to_string());
        Task::none()
    }

    pub(crate) fn station_deleted(&mut self, id: String, result: Result<(), String>) {
        self.station_delete_pending.remove(&id);
        match result {
            Ok(()) => {
                let updated: Vec<_> = self
                    .stations
                    .iter()
                    .filter(|station| station.id != id)
                    .cloned()
                    .collect();
                if let Err(error) = stations::save(&self.services.paths.data_dir, &updated) {
                    self.error = Some(format!("Stazione eliminata sul server, ma non salvata localmente: {error}"));
                    return;
                }
                self.stations = updated;
                self.error = None;
                self.status = Some("Stazione DAAP eliminata sul server".to_string());
            }
            Err(error) => self.error = Some(format!("Stazione DAAP non eliminata: {error}")),
        }
    }

    fn play_daap_station(&mut self, definition: StationDefinition) -> Task<Message> {
        let Some(cloud_id) = definition.daap_cloud_id else {
            self.error = Some("ID cloud DAAP della stazione mancante.".to_string());
            return Task::none();
        };
        self.station_generation += 1;
        let generation = self.station_generation;
        self.station = Some(StationPlayback {
            id: cloud_id.to_string(),
            hash: None,
            // Una stringa vuota indica il primo caricamento DAAP.
            next: Some(String::new()),
            generation,
            loading: false,
            ready: false,
            play_when_loaded: false,
            source: ContinuationSource::Daap,
            last_page_ids: None,
        });
        self.request_station_page(false)
    }

    fn play_local_station(&mut self, definition: StationDefinition) -> Task<Message> {
        self.station_generation += 1;
        let generation = self.station_generation;
        self.station = Some(StationPlayback {
            id: definition.id,
            hash: None,
            next: Some(stations::initial_local_cursor()),
            generation,
            loading: false,
            ready: false,
            play_when_loaded: false,
            source: ContinuationSource::Local,
            last_page_ids: None,
        });
        self.request_station_page(false)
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
            hash: None,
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
        let local_definition = match &source {
            ContinuationSource::Local => self
                .stations
                .iter()
                .find(|definition| definition.id == id)
                .cloned(),
            _ => None,
        };
        if matches!(&source, ContinuationSource::Local) && local_definition.is_none() {
            station.loading = false;
            station.play_when_loaded = false;
            self.station = None;
            self.transport = am_audio::Transport::Ended;
            self.error = Some("Definizione della stazione locale non trovata.".to_string());
            return Task::none();
        }
        let catalog = self.services.catalog.clone_refs();
        let data_dir = self.services.paths.data_dir.clone();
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
                ContinuationSource::Daap => {
                    let cloud_id = request_id.parse::<u32>().map_err(|_| {
                        "ID cloud DAAP non numerico nella stazione".to_string()
                    })?;
                    let offset = if next.is_empty() {
                        None
                    } else {
                        Some(next.parse::<u32>().map_err(|_| {
                            "offset DAAP non numerico nella stazione".to_string()
                        })?)
                    };
                    catalog
                        .apple_daap_station_page(&data_dir, cloud_id, offset)
                        .await
                        .map_err(|e| e.to_string())
                }
                ContinuationSource::Local => {
                    let definition = local_definition
                        .ok_or_else(|| "Definizione locale mancante.".to_string())?;
                    stations::local_station_page(&catalog, &definition, Some(&next)).await
                }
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
                let playlist_source =
                    matches!(&station.source, ContinuationSource::Playlist { .. });
                // A repeated playlist URL is harmless only when it returned new
                // tracks. Apple, local and DAAP stations are open-ended sources
                // and must not be mistaken for a finite playlist page. DAAP
                // rotates its cached IDs when the server returns the same list.
                let repeated_page = playlist_source
                    && !tracks.is_empty()
                    && station
                        .last_page_ids
                        .as_ref()
                        .is_some_and(|previous| previous == &page_ids);
                if playlist_source && !tracks.is_empty() {
                    station.last_page_ids = Some(page_ids);
                }
                match station.source.clone() {
                    ContinuationSource::Station => {
                        // MusicKit's next-tracks action is a stateful POST. The
                        // response link can be identical on every batch.
                        station.next = (!tracks.is_empty())
                            .then(|| format!("/v1/me/stations/next-tracks/{id}"));
                    }
                    ContinuationSource::Daap => {
                        // The catalog rotates a finite DAAP container when the
                        // server returns the same IDs. Keep the continuation:
                        // a repeated page is not the end of this station.
                        station.next = next.clone();
                    }
                    ContinuationSource::Local => {
                        // The local provider returns a cursor for the next
                        // batch. Never turn the end of a local page into the
                        // end of the station.
                        station.next = (!tracks.is_empty()).then(|| {
                            next.clone()
                                .unwrap_or_else(stations::initial_local_cursor)
                        });
                    }
                    ContinuationSource::Playlist { .. } => {
                        station.next = if repeated_page { None } else { next.clone() };
                    }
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
