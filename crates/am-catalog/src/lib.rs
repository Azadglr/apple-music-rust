//! Provider-neutral catalog facade.
//!
//! The UI talks to this crate and never to `am-applemusic` directly, which keeps two
//! promises:
//!
//! * Apple can be replaced or absent (offline, no account) without the UI knowing;
//! * a local track and a streaming track are the *same* [`Track`] shape, so the player,
//!   the queue and the history have one model.
//!
//! Local results always win on identical title/artist, because the file is already
//! available and needs no network.

use std::collections::HashMap;
use std::sync::Arc;

pub mod downloads;

pub use downloads::{
    DownloadError, DownloadManager, DownloadOptions, DownloadRecord, DownloadStatus,
};

use am_applemusic::search::{Item, Kind, Section, Suggestions};
use am_applemusic::AppleClient;
use am_cloudsync::daap::TrackMetadataEdit;
use am_cloudsync::track_assets;
use am_cloudsync::track_tags::TrackTags;
use am_core::{Album, Id, QualityTier, Track};
use am_db::{Db, DbError, LocalTrack};
use parking_lot::{Mutex, RwLock};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum CatalogError {
    #[error("apple music: {0}")]
    Apple(#[from] am_applemusic::AppleError),
    #[error("cloud sync: {0}")]
    CloudSync(#[from] am_cloudsync::CloudSyncError),
    #[error("database: {0}")]
    Db(#[from] DbError),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("apple music is not connected")]
    NotConnected,
    /// The server took the edit but does not report these values back.
    #[error("il server Apple non ha applicato: {0}")]
    NotSynced(String),
}

/// Where a track comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Local,
    Apple,
}

/// Combined search result.
#[derive(Debug, Clone, Default)]
pub struct SearchResults {
    pub tracks: Vec<Track>,
    pub albums: Vec<Album>,
    pub artists: Vec<am_core::Artist>,
    pub playlists: Vec<am_core::Playlist>,
    /// Apple's search page, in Apple's order.
    pub sections: Vec<Section>,
    /// Matches from the local library.
    pub local: Vec<Track>,
}

const DAAP_STATION_PAGE_SIZE: usize = 10;

/// Caché di una stazione DAAP e cursor assoluto per il prossimo refresh.
#[derive(Debug, Clone)]
struct DaapStationCacheEntry {
    ids: Vec<u32>,
    refresh_after: u32,
}

impl DaapStationCacheEntry {
    fn new(ids: Vec<u32>, cursor: u32) -> Self {
        let interval = ids.len().max(DAAP_STATION_PAGE_SIZE).min(u32::MAX as usize) as u32;
        Self {
            ids,
            refresh_after: cursor.saturating_add(interval),
        }
    }

    fn accepts(&self, requested_offset: u32) -> bool {
        !self.ids.is_empty() && requested_offset < self.refresh_after
    }
}

/// Cursor usato dopo un refresh: lo stesso elenco conserva la posizione
/// assoluta, una nuova generazione riparte da zero.
fn daap_station_refresh_cursor(initial: bool, same_ids: bool, requested_offset: u32) -> u32 {
    if !initial && same_ids {
        requested_offset
    } else {
        0
    }
}

/// Catalog service.
#[derive(Clone)]
pub struct Catalog {
    db: Db,
    apple: Arc<RwLock<Option<Arc<AppleClient>>>>,
    /// Mappa DAAP `miid` → brano, condivisa dalle clone e riempita una sola volta
    /// per la riproduzione di una stazione.
    daap_library_cache: Arc<Mutex<Option<Vec<am_cloudsync::daap::DaapTrackRef>>>>,
    /// Elenchi `miid` delle stazioni, paginati localmente senza riscaricarli.
    daap_station_cache: Arc<Mutex<std::collections::HashMap<u32, DaapStationCacheEntry>>>,
}

impl Catalog {
    pub fn new(db: Db, apple: Option<Arc<AppleClient>>) -> Self {
        Self {
            db,
            apple: Arc::new(RwLock::new(apple)),
            daap_library_cache: Arc::new(Mutex::new(None)),
            daap_station_cache: Arc::new(Mutex::new(std::collections::HashMap::new())),
        }
    }

    /// Builds a catalog over a shared client slot, so connecting later is visible here.
    pub fn with_shared(db: Db, apple: Arc<RwLock<Option<Arc<AppleClient>>>>) -> Self {
        Self {
            db,
            apple,
            daap_library_cache: Arc::new(Mutex::new(None)),
            daap_station_cache: Arc::new(Mutex::new(std::collections::HashMap::new())),
        }
    }

    /// Home as Apple Music builds it for this account, with the charts.
    pub async fn apple_home(&self) -> Result<Vec<am_applemusic::home::HomeSection>, CatalogError> {
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        Ok(apple.home().await?)
    }

    /// The editorial "Browse" page of the storefront.
    pub async fn apple_radio(
        &self,
    ) -> Result<Vec<am_applemusic::browse::BrowseBlock>, CatalogError> {
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        Ok(apple.radio().await?)
    }

    pub async fn apple_browse(
        &self,
    ) -> Result<Vec<am_applemusic::browse::BrowseBlock>, CatalogError> {
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        Ok(apple.browse().await?)
    }

    pub async fn apple_station(&self, id: &str) -> Result<Vec<Track>, CatalogError> {
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        Ok(apple.station_tracks(id).await?)
    }

    pub async fn apple_station_page(
        &self,
        id: &str,
        next: Option<&str>,
    ) -> Result<am_applemusic::home::StationPage, CatalogError> {
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        Ok(apple.station_page(id, next).await?)
    }

    /// Songs with the feel of `track`: what Apple would go on with, the ones of
    /// its genre first and never `track` again in another version. In `next`,
    /// the id of the station they come from.
    pub async fn similar_songs(
        &self,
        track: &Track,
    ) -> Result<am_applemusic::home::StationPage, CatalogError> {
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        let found = if is_local(&track.id.0) {
            // Apple does not know the files of this computer, only their songs.
            let sections = apple
                .search_page(&format!("{} {}", track.title, track.artist))
                .await?;
            sections
                .into_iter()
                .flat_map(|section| section.items)
                .filter_map(|item| item.track)
                .find(|found| same_title_and_artist(found, track))
                .ok_or_else(|| {
                    CatalogError::NotFound(format!("«{}» non è su Apple Music", track.title))
                })?
        } else {
            track.clone()
        };
        let seed = found.id.0.clone();
        // Each call to a station answers with ten other songs. A few of them
        // leave enough to choose from.
        let own = format!("ra.{seed}");
        let created = async {
            let station = apple
                .create_autoplay_station(std::slice::from_ref(&seed))
                .await?;
            let (first, second, third) = tokio::join!(
                apple.station_page(&station.id, None),
                apple.station_page(&station.id, None),
                apple.station_page(&station.id, None),
            );
            let mut tracks = station.tracks;
            for page in [first, second, third] {
                match page {
                    Ok(page) => tracks.extend(page.tracks),
                    Err(error) => tracing::warn!(%error, "brani simili: pagina non arrivata"),
                }
            }
            Ok::<_, am_applemusic::AppleError>((station.id, tracks))
        };
        // The station of the song itself, for songs of the catalog.
        let (created, page) = tokio::join!(created, apple.station_page(&own, None));
        let (id, mut tracks) = created.unwrap_or_else(|error| {
            tracing::warn!(%error, "brani simili: uso la stazione del brano");
            (own, Vec::new())
        });
        match page {
            Ok(page) => tracks.extend(page.tracks),
            Err(error) if tracks.is_empty() => return Err(error.into()),
            Err(_) => {}
        }
        Ok(am_applemusic::home::StationPage {
            tracks: pick_similar(&found, tracks),
            next: Some(id),
        })
    }

    /// Resolves the deterministic station used by the official **Create
    /// Station** action. A catalog song needs no library membership; a library
    /// song is looked up only to find its catalog twin. No library write is
    /// performed here.
    pub async fn apple_station_for_track(
        &self,
        track: &Track,
    ) -> Result<am_applemusic::home::StationDetails, CatalogError> {
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        let catalog_id = if track.id.0.starts_with("i.") {
            let resources = self.apple_library_song_resources().await?;
            resources
                .iter()
                .find(|resource| resource.id.as_str() == track.id.as_str())
                .and_then(|resource| {
                    let playback_id = resource.playback_id();
                    (playback_id != resource.id)
                        .then(|| playback_id.to_string())
                        .or_else(|| {
                            resource
                                .relationships
                                .catalog
                                .data
                                .first()
                                .map(|song| song.id.clone())
                        })
                })
                .ok_or_else(|| {
                    CatalogError::NotFound(format!(
                        "il brano non ha un ID catalogo per creare la stazione: {}",
                        track.id
                    ))
                })?
        } else {
            track.id.0.clone()
        };
        let station_id = if catalog_id.starts_with("ra.") {
            catalog_id
        } else {
            format!("ra.{catalog_id}")
        };
        Ok(apple.station_details(&station_id).await?)
    }

    /// Pagina di una stazione Genius letta direttamente dal DAAP.
    ///
    /// `cloud_id` è il `miid` della playlist; `offset` è un cursor numerico,
    /// non un URL MusicKit. I brani mantengono il `ulid` `i.*`, supportato dal
    /// resolver webPlayback già usato per la libreria. Se il server restituisce
    /// lo stesso elenco, il cursor ruota sulla cache invece di terminare la
    /// stazione; un elenco nuovo riparte dalla nuova generazione.
    pub async fn apple_daap_station_page(
        &self,
        data_dir: &std::path::Path,
        cloud_id: u32,
        offset: Option<u32>,
    ) -> Result<am_applemusic::home::StationPage, CatalogError> {
        let client = am_cloudsync::daap::DaapClient::connect(data_dir).await?;
        let initial = offset.is_none();
        let requested_offset = offset.unwrap_or(0);
        let cached = self.daap_station_cache.lock().get(&cloud_id).cloned();
        let (ids, cursor) = match (initial, cached) {
            (false, Some(entry)) if entry.accepts(requested_offset) => {
                (entry.ids, requested_offset)
            }
            (_, cached) => {
                let fresh = client.station_item_cloud_ids(cloud_id).await?;
                if fresh.is_empty() {
                    // Un refresh vuoto non deve cancellare l'ultimo elenco
                    // utilizzabile: la stazione non si ferma per un errore
                    // transitorio del server.
                    match cached {
                        Some(entry) if !entry.ids.is_empty() => {
                            let ids = entry.ids;
                            let refreshed =
                                DaapStationCacheEntry::new(ids.clone(), requested_offset);
                            self.daap_station_cache.lock().insert(cloud_id, refreshed);
                            (ids, requested_offset)
                        }
                        _ => (fresh, 0),
                    }
                } else {
                    let same = cached
                        .as_ref()
                        .is_some_and(|entry| entry.ids.as_slice() == fresh.as_slice());
                    // Il cursore è assoluto: il modulo viene applicato solo
                    // dentro la pagina. Azzerarlo qui blocca le stazioni con
                    // un solo brano al primo refresh.
                    let cursor = daap_station_refresh_cursor(initial, same, requested_offset);
                    let refreshed = DaapStationCacheEntry::new(fresh.clone(), cursor);
                    self.daap_station_cache.lock().insert(cloud_id, refreshed);
                    (fresh, cursor)
                }
            }
        };
        if ids.is_empty() {
            return Ok(am_applemusic::home::StationPage {
                tracks: Vec::new(),
                next: None,
            });
        }
        let library = self.daap_library(&client).await?;
        let page = daap_station_page_from_ids(&ids, &library, cursor as usize);
        let expected = DAAP_STATION_PAGE_SIZE.min(ids.len());
        if page.tracks.len() < expected {
            tracing::warn!(
                station = cloud_id,
                missing = expected - page.tracks.len(),
                "alcuni item DAAP non hanno un brano nella libreria"
            );
        }
        Ok(page)
    }

    async fn resolve_activity_container(
        apple: &AppleClient,
        track: &Track,
        container: Option<am_applemusic::activity::ActivityContainer>,
    ) -> Option<am_applemusic::activity::ActivityContainer> {
        let mut container = container;
        if let Some(am_applemusic::activity::ActivityContainer::Radio { id, hash }) = &mut container
        {
            if hash.is_none() {
                match apple.station_details(id).await {
                    Ok(details) => *hash = details.hash,
                    Err(error) => {
                        tracing::warn!(%error, station_id = %id, "could not resolve station hash")
                    }
                }
            }
            return container;
        }
        if let Some(album_id) = track.album_id.as_ref() {
            return Some(am_applemusic::activity::ActivityContainer::Album(
                album_id.0.clone(),
            ));
        }
        // Search results do not always include the album relationship. Use
        // Apple's own song link rather than inventing a container: the recent
        // service does not materialize a container-less play.
        match apple.song_links(track.id.as_str()).await {
            Ok(links) => links
                .album
                .map(am_applemusic::activity::ActivityContainer::Album),
            Err(error) => {
                tracing::warn!(%error, "could not resolve activity album");
                None
            }
        }
    }

    /// Reports an Apple catalog track start to MusicKit's recent-played
    /// activity service. Local files and signed-out/offline catalogs return
    /// `false` without making a request.
    pub async fn apple_track_started(
        &self,
        track: &Track,
        container: Option<am_applemusic::activity::ActivityContainer>,
    ) -> Result<bool, CatalogError> {
        if track.id.as_str().starts_with("local:") {
            return Ok(false);
        }
        let Some(apple) = self.apple() else {
            return Ok(false);
        };
        if !apple.credentials().can_use_account() {
            return Ok(false);
        }
        let container = Self::resolve_activity_container(&apple, track, container).await;
        let body = match container {
            Some(container) => am_applemusic::activity::track_started_in(track, container),
            None => am_applemusic::activity::track_started(track),
        };
        let Some(body) = body else {
            return Ok(false);
        };
        apple.send_play_activity(body).await?;
        Self::refresh_after_activity(&apple).await;
        Ok(true)
    }

    /// Reports the end of an Apple catalog playback and refreshes Recent.
    pub async fn apple_track_ended(
        &self,
        track: &Track,
        container: Option<am_applemusic::activity::ActivityContainer>,
        initial_position_ms: u64,
        position_ms: u64,
        started_at_ms: u64,
        end_reason_type: u8,
    ) -> Result<bool, CatalogError> {
        if track.id.as_str().starts_with("local:") {
            return Ok(false);
        }
        let Some(apple) = self.apple() else {
            return Ok(false);
        };
        if !apple.credentials().can_use_account() {
            return Ok(false);
        }
        let container = Self::resolve_activity_container(&apple, track, container).await;
        let body = match container {
            Some(container) => am_applemusic::activity::track_ended_in_from_with_reason(
                track,
                container,
                initial_position_ms,
                position_ms,
                started_at_ms,
                end_reason_type,
            ),
            None => am_applemusic::activity::track_ended_from_with_reason(
                track,
                initial_position_ms,
                position_ms,
                started_at_ms,
                end_reason_type,
            ),
        };
        let Some(body) = body else {
            return Ok(false);
        };
        apple.send_play_activity(body).await?;
        Self::refresh_after_activity(&apple).await;
        Ok(true)
    }

    async fn refresh_after_activity(apple: &AppleClient) {
        // The original web client invalidates this shelf two seconds after
        // playActivity. Keep telemetry best-effort: a refresh failure must not
        // hide the local history update.
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        if let Err(error) = apple.refresh_recently_played().await {
            tracing::warn!(%error, "recently played shelf refresh failed");
        }
    }

    /// The shared client slot.
    pub fn client_slot(&self) -> Arc<RwLock<Option<Arc<AppleClient>>>> {
        self.apple.clone()
    }

    fn apple(&self) -> Option<Arc<AppleClient>> {
        self.apple.read().clone()
    }

    pub fn has_apple(&self) -> bool {
        self.apple.read().is_some()
    }

    /// Cheap handle clone for `Task::perform` closures.
    pub fn clone_refs(&self) -> Catalog {
        self.clone()
    }

    async fn daap_library(
        &self,
        client: &am_cloudsync::daap::DaapClient,
    ) -> Result<Vec<am_cloudsync::daap::DaapTrackRef>, CatalogError> {
        if let Some(tracks) = self.daap_library_cache.lock().clone() {
            return Ok(tracks);
        }
        let tracks = client.library_tracks().await?;
        *self.daap_library_cache.lock() = Some(tracks.clone());
        Ok(tracks)
    }

    /// The underlying database.
    pub fn db(&self) -> &Db {
        &self.db
    }

    /// Creates the persistent offline-download façade over this catalog's DB.
    /// The directory is normally `am_config::Paths::downloads_dir()`.
    pub fn downloads(
        &self,
        directory: impl Into<std::path::PathBuf>,
    ) -> downloads::DownloadManager {
        downloads::DownloadManager::new(self.db.clone(), directory)
    }

    /// Resolves an Apple id for offline playback, returning `None` for rows that
    /// are not complete or whose local file is no longer present.
    pub async fn offline_path(
        &self,
        apple_id: &str,
    ) -> Result<Option<std::path::PathBuf>, CatalogError> {
        let Some(path) = self.db.apple_download_path(apple_id).await? else {
            return Ok(None);
        };
        let path = std::path::PathBuf::from(path);
        Ok(path.is_file().then_some(path))
    }

    /// Filesystem path of a local row, resolved by its `local:<id>` track id.
    pub async fn local_path(&self, row: i64) -> Result<std::path::PathBuf, CatalogError> {
        let rows = self.db.list_local_tracks().await?;
        rows.into_iter()
            .find(|r| r.id == row)
            .map(|r| std::path::PathBuf::from(r.path))
            .ok_or_else(|| CatalogError::NotFound(format!("local:{row}")))
    }

    /// All local tracks, as domain tracks.
    pub async fn local_tracks(&self) -> Result<Vec<Track>, CatalogError> {
        let rows = self.db.list_local_tracks().await?;
        let covers = self.db.custom_covers().await?;
        Ok(rows
            .iter()
            .map(|row| local_to_track(row, covers.get(&row.path)))
            .collect())
    }

    /// Local albums, grouped from the tracks.
    pub async fn local_albums(&self) -> Result<Vec<Album>, CatalogError> {
        let rows = self.db.list_local_tracks().await?;
        let covers = self.db.custom_covers().await?;
        let mut out: Vec<Album> = Vec::new();
        for row in rows {
            if let Some(album) = out
                .iter_mut()
                .find(|a| a.title == row.album && a.artist == row.artist)
            {
                if album.artwork.is_none() {
                    album.artwork = covers.get(&row.path).map(file_artwork);
                }
                continue;
            }
            out.push(Album {
                id: Id::new(format!("local:{}", row.album)),
                title: row.album.clone(),
                artist: row.artist.clone(),
                artwork: covers.get(&row.path).map(file_artwork),
                track_count: None,
                release_date: None,
                best_quality: Some(tier_of(&row)),
                about: Default::default(),
            });
        }
        Ok(out)
    }

    /// Tracks of a local album.
    pub async fn local_album_tracks(&self, album: &str) -> Result<Vec<Track>, CatalogError> {
        let rows = self.db.list_local_tracks().await?;
        let covers = self.db.custom_covers().await?;
        Ok(rows
            .iter()
            .filter(|r| r.album == album)
            .map(|row| local_to_track(row, covers.get(&row.path)))
            .collect())
    }

    /// Every distinct local artist.
    pub async fn local_artists(&self) -> Result<Vec<am_core::Artist>, CatalogError> {
        let rows = self.db.list_local_tracks().await?;
        let mut out: Vec<am_core::Artist> = Vec::new();
        for row in rows {
            if out.iter().any(|a| a.name == row.artist) {
                continue;
            }
            out.push(am_core::Artist {
                id: Id::new(format!("local:{}", row.artist)),
                name: row.artist.clone(),
            });
        }
        Ok(out)
    }

    pub async fn search_suggestions(&self, term: &str) -> Result<Suggestions, CatalogError> {
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        Ok(apple.search_suggestions(term).await?)
    }

    pub async fn search_categories(&self) -> Result<Vec<Item>, CatalogError> {
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        Ok(apple.search_categories().await?)
    }

    pub async fn category_playlists(&self, id: &str) -> Result<Vec<Item>, CatalogError> {
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        Ok(apple.category_playlists(id).await?)
    }

    /// Search across both providers.
    pub async fn search(&self, term: &str, limit: u32) -> Result<SearchResults, CatalogError> {
        let needle = term.trim().to_lowercase();
        let mut results = SearchResults::default();
        if needle.is_empty() {
            return Ok(results);
        }

        for track in self.local_tracks().await? {
            if track.title.to_lowercase().contains(&needle)
                || track.artist.to_lowercase().contains(&needle)
            {
                results.tracks.push(track);
            }
        }

        results.local = results.tracks.clone();

        if let Some(apple) = self.apple() {
            results.sections = apple.search_page(term).await?;
            let mut seen = std::collections::HashSet::new();
            let items: Vec<&Item> = results
                .sections
                .iter()
                .flat_map(|section| &section.items)
                .filter(|item| seen.insert(item.id.as_str()))
                .collect();
            for item in items {
                match item.kind {
                    Kind::Song => results.tracks.extend(item.track.clone()),
                    Kind::Playlist => results.playlists.push(am_core::Playlist {
                        id: Id::new(item.id.clone()),
                        name: item.title.clone(),
                        description: None,
                        artwork: item.artwork.clone(),
                        track_count: None,
                        curator: Some(item.subtitle.clone()),
                        modified: None,
                        copyright: None,
                        editable: false,
                    }),
                    _ => {}
                }
            }
        }
        results.tracks.truncate(limit as usize);
        Ok(results)
    }

    /// The artist and album ids of an Apple song.
    pub async fn song_links(
        &self,
        id: &str,
    ) -> Result<am_applemusic::client::SongLinks, CatalogError> {
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        Ok(apple.song_links(id).await?)
    }

    /// The video of a song: the one Apple ties to it or, since it often ties
    /// none, the one with its name.
    pub async fn song_video(
        &self,
        track: &Track,
    ) -> Result<Option<am_applemusic::home::HomeItem>, CatalogError> {
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        let id = track.id.as_str();
        if !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit()) {
            match apple.song_videos(id).await {
                Ok(videos) if !videos.is_empty() => return Ok(videos.into_iter().next()),
                Ok(_) => {}
                Err(error) => tracing::warn!(%error, "videos of the song unavailable"),
            }
        }
        let term = format!("{} {}", track.title, track.artist);
        let found = apple.search_videos(&term).await?;
        Ok(video_of(track, found))
    }

    /// The videos of the songs of an album.
    pub async fn album_videos(
        &self,
        id: &str,
    ) -> Result<Vec<am_applemusic::home::HomeItem>, CatalogError> {
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        Ok(apple.album_videos(id).await?)
    }

    /// A page of Apple's editors: its name and what is on it.
    pub async fn apple_room(
        &self,
        room: &am_applemusic::link::Room,
    ) -> Result<(String, Vec<Item>), CatalogError> {
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        Ok(apple.room(room).await?)
    }

    /// Everything the page of an artist shows.
    pub async fn apple_artist_page(
        &self,
        id: &str,
    ) -> Result<am_applemusic::artist::ArtistPage, CatalogError> {
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        Ok(apple.artist_page(id).await?)
    }

    /// Apple album details as domain albums plus tracks with measured qualities.
    pub async fn apple_album(&self, id: &str) -> Result<(Album, Vec<Track>), CatalogError> {
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        let resource = apple.album(id).await?;
        let album = resource.to_album();
        let tracks = resource
            .track_list()
            .data
            .iter()
            .map(|s| s.to_track())
            .collect();
        Ok((album, tracks))
    }

    /// Adds a catalog album (`albums`) or playlist (`playlists`) to the
    /// account's library.
    pub async fn add_to_apple_library(&self, kind: &str, id: &str) -> Result<(), CatalogError> {
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        Ok(apple.add_library_collection(kind, id).await?)
    }

    /// Appends many Apple songs to one of the account's playlists.
    pub async fn add_all_to_apple_playlist(
        &self,
        playlist: &str,
        ids: &[String],
    ) -> Result<(), CatalogError> {
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        Ok(apple.add_playlist_tracks(playlist, ids).await?)
    }

    /// Appends a song to one of the account's playlists.
    pub async fn add_to_apple_playlist(
        &self,
        playlist: &str,
        id: &str,
    ) -> Result<(), CatalogError> {
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        Ok(apple.add_playlist_track(playlist, id).await?)
    }

    /// Adds a song at the beginning of one of the account's playlists.
    pub async fn add_to_apple_playlist_front(
        &self,
        playlist: &str,
        id: &str,
    ) -> Result<(), CatalogError> {
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        Ok(apple.prepend_playlist_track(playlist, id).await?)
    }

    /// Appends a track to one of the account's playlists. Only a song
    /// Apple's library already keeps enters one: catalog and library songs
    /// go in by their own id, while a track of this computer first has to
    /// be loaded in the cloud library (the direct upload of the app).
    pub async fn add_track_to_apple_playlist(
        &self,
        playlist: &str,
        track: &Track,
    ) -> Result<(), CatalogError> {
        if local_row(&track.id.0).is_some() {
            return Err(CatalogError::NotFound(format!(
                "{} — {}: il brano è solo su questo computer e non può ancora entrare in una playlist Apple: caricalo prima nella libreria cloud, poi aggiungilo dai Brani libreria",
                track.artist, track.title
            )));
        }
        self.add_to_apple_playlist(playlist, &track.id.0).await
    }

    /// Adds a track at the beginning of an account playlist, with the same
    /// local-track guard as the append operation.
    pub async fn add_track_to_apple_playlist_front(
        &self,
        playlist: &str,
        track: &Track,
    ) -> Result<(), CatalogError> {
        if local_row(&track.id.0).is_some() {
            return Err(CatalogError::NotFound(format!(
                "{} — {}: il brano è solo su questo computer e non può ancora entrare in una playlist Apple: caricalo prima nella libreria cloud, poi aggiungilo dai Brani libreria",
                track.artist, track.title
            )));
        }
        self.add_to_apple_playlist_front(playlist, &track.id.0)
            .await
    }

    /// Matches a local track with its REST library twin. Custom uploads can
    /// have an empty artist in Apple's response; for those, a compatible
    /// duration is required instead of artist equality. Library-only songs
    /// use the same fallback because they have no catalog artist to compare.
    fn cloud_twin_matches(candidate: &Track, local: &Track) -> bool {
        if !candidate.title.eq_ignore_ascii_case(&local.title) {
            return false;
        }
        let duration = match (candidate.duration_ms, local.duration_ms) {
            (Some(candidate), Some(local)) => Some(candidate.abs_diff(local) <= 3_000),
            _ => None,
        };
        let candidate_artist = candidate.artist.trim();
        let local_artist = local.artist.trim();
        let same_artist = !candidate_artist.is_empty()
            && !local_artist.is_empty()
            && candidate_artist.eq_ignore_ascii_case(local_artist);
        if same_artist {
            return duration != Some(false);
        }
        let artist_missing = candidate_artist.is_empty() || local_artist.is_empty();
        let library_only = candidate.id.0.starts_with("i.");
        duration == Some(true) && (artist_missing || library_only)
    }

    async fn find_cloud_twin_resource(
        &self,
        local: &Track,
    ) -> Result<Option<(Track, String, String)>, CatalogError> {
        let resources = self.apple_library_song_resources().await?;
        for resource in resources {
            let candidate = resource.to_track();
            if Self::cloud_twin_matches(&candidate, local) {
                let kind = resource.kind.clone().unwrap_or_else(|| {
                    if resource.id.starts_with("i.") {
                        "library-songs".to_string()
                    } else {
                        "songs".to_string()
                    }
                });
                return Ok(Some((candidate, resource.id.clone(), kind)));
            }
        }
        Ok(None)
    }

    /// Finds the cloud twin through every library page. A custom song can be
    /// beyond the first hundred rows, and its REST id is the opaque `i.…` id
    /// required by the playlist endpoint.
    async fn find_cloud_twin(&self, local: &Track) -> Result<Option<Track>, CatalogError> {
        Ok(self
            .find_cloud_twin_resource(local)
            .await?
            .map(|(track, _, _)| track))
    }

    /// Rimuove un brano custom dalla libreria locale e, se presente, dal gemello
    /// nella libreria cloud. Il file audio locale non viene cancellato.
    /// La DELETE cloud viene fatta prima: se fallisce, la riga locale resta
    /// e il prossimo sync non la fa sembrare eliminata.
    pub async fn remove_track_from_library(&self, track: &Track) -> Result<(), CatalogError> {
        let row = local_row(&track.id.0);
        let mut cloud_id = track.id.0.starts_with("i.").then(|| track.id.0.clone());

        if row.is_some() && cloud_id.is_none() && self.has_apple() {
            if let Some((_, id, _)) = self.find_cloud_twin_resource(track).await? {
                cloud_id = Some(id);
            }
        }

        if let Some(id) = cloud_id {
            let apple = self.apple().ok_or(CatalogError::NotConnected)?;
            apple.delete_library_song(&id).await?;
        }

        if let Some(row) = row {
            let path = self.local_path(row).await?;
            self.db
                .delete_local_track(&path.display().to_string())
                .await?;
        }
        Ok(())
    }

    /// Uploads the file of a local track straight into the account's cloud
    /// library (the Genius Fiber / UCGovernor flow of the official client,
    /// documented in the project README) and waits until Apple's
    /// library answers for it, so the song can join playlists and reorder
    /// like every other track of the account.
    ///
    /// Returns the cloud twin of the track: a song with the library id
    /// (`i.…`) once Apple has it, or the untouched local one when the
    /// upload is queued but Apple has not listed the song yet.
    pub async fn upload_track_to_cloud(
        &self,
        track: &Track,
        data_dir: &std::path::Path,
    ) -> Result<Track, CatalogError> {
        let row_id = local_row(&track.id.0)
            .ok_or_else(|| CatalogError::NotFound("il brano non è un brano locale".into()))?;
        let row = self
            .db
            .list_local_tracks()
            .await?
            .into_iter()
            .find(|r| r.id == row_id)
            .ok_or_else(|| CatalogError::NotFound(format!("local:{row_id}")))?;
        // Già in libreria (upload precedenti): niente nuovo upload, si
        // aggiunge direttamente il gemello, come per un brano normale.
        if let Some(twin) = self.find_cloud_twin(track).await? {
            tracing::info!(title = %row.title, "brano già in libreria cloud: niente nuovo upload");
            return Ok(twin);
        }
        let artwork = self
            .db
            .custom_info(&row.path)
            .await?
            .and_then(|info| info.cover)
            .and_then(|path| std::fs::read(path).ok())
            .or_else(|| {
                am_meta::read_artwork(std::path::Path::new(&row.path)).map(|(bytes, _)| bytes)
            });
        let upload = am_cloudsync::upload::TrackUpload {
            persistent_id: track.id.0.clone(),
            title: row.title.clone(),
            artist: row.artist.clone(),
            album: row.album.clone(),
            duration_ms: row.duration_ms.unwrap_or(track.duration_ms.unwrap_or(0)),
            path: std::path::PathBuf::from(&row.path),
            artwork,
        };
        let outcome = am_cloudsync::upload::upload_track(data_dir, &upload)
            .await
            .map_err(|e| CatalogError::NotFound(format!("upload: {e}")))?;
        if outcome.status != 0 {
            return Err(CatalogError::NotFound(format!(
                "upload rifiutato dal server (status {}): {}",
                outcome.status, outcome.message
            )));
        }
        if let Some(cloud_id) = outcome.cloud_id.as_deref() {
            tracing::info!(%cloud_id, "upload custom completato; attendo il gemello REST");
        }
        // Apple impiega qualche secondo a rendere il brano visibile nella
        // libreria: cerca il gemello in tutte le pagine della lista.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(45);
        while std::time::Instant::now() < deadline {
            match self.find_cloud_twin(track).await {
                Ok(Some(twin)) => return Ok(twin),
                Ok(None) => {}
                Err(error) => {
                    tracing::warn!(%error, "library lookup failed while waiting for custom upload");
                }
            }
            tokio::time::sleep(std::time::Duration::from_secs(4)).await;
        }
        Ok(track.clone())
    }

    /// Moves a song of one of the account's own playlists, saving the order
    /// on Apple's servers the way their web player does.
    pub async fn reorder_apple_playlist(
        &self,
        playlist: &str,
        from: usize,
        to: usize,
    ) -> Result<(), CatalogError> {
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        Ok(apple.reorder_playlist(playlist, from, to).await?)
    }

    /// Takes a song out of one of the account's playlists.
    pub async fn remove_from_apple_playlist(
        &self,
        playlist: &str,
        id: &str,
    ) -> Result<(), CatalogError> {
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        Ok(apple.remove_playlist_track(playlist, id).await?)
    }

    /// Deletes one of the account's own playlists on Apple's servers: the
    /// playlist disappears from the cloud library too, like the web player.
    pub async fn delete_apple_playlist(&self, playlist: &str) -> Result<(), CatalogError> {
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        Ok(apple.delete_playlist(playlist).await?)
    }

    /// Creates one of the account's own playlists on Apple's servers and
    /// returns the id Apple assigned to it.
    pub async fn create_apple_playlist(
        &self,
        name: &str,
        description: Option<&str>,
    ) -> Result<String, CatalogError> {
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        Ok(apple.create_playlist(name, description).await?)
    }

    /// Links a cloud playlist to its catalog counterpart, so that the
    /// official Apple clients show its pin on every other device.
    pub async fn link_apple_playlist_catalog(&self, playlist: &str) -> Result<(), CatalogError> {
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        Ok(apple.link_catalog(playlist).await?)
    }

    /// "Suggest less like this": stores a dislike on the song, which Apple
    /// uses to tune the recommendations of every device of the account.
    pub async fn suggest_less(&self, id: &str) -> Result<(), CatalogError> {
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        Ok(apple
            .rate_song(id, am_applemusic::track_actions::DISLIKE)
            .await?)
    }

    /// Pins (`pin` true) or unpins a library song of the account.
    pub async fn pin_library_song(&self, id: &str, pin: bool) -> Result<(), CatalogError> {
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        if pin {
            Ok(apple.pin_song(id).await?)
        } else {
            Ok(apple.unpin_song(id).await?)
        }
    }

    /// The library songs the account has pinned.
    pub async fn pinned_library_songs(&self) -> Result<Vec<String>, CatalogError> {
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        Ok(apple
            .library_pins()
            .await?
            .into_iter()
            .map(|(id, _)| id)
            .filter(|id| id.starts_with("i."))
            .collect())
    }

    /// Adds a track at a random place of an account playlist: it goes in last
    /// and is then moved to `slot` (a number the caller draws), which Apple's
    /// servers store like any other order change.
    pub async fn add_track_to_apple_playlist_random(
        &self,
        playlist: &str,
        track: &Track,
        slot: usize,
    ) -> Result<(), CatalogError> {
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        let before = apple
            .library_playlist(playlist)
            .await?
            .track_list()
            .data
            .len();
        self.add_track_to_apple_playlist(playlist, track).await?;
        let to = slot % (before + 1);
        if to < before {
            // The order is already saved: a refused move leaves the song last.
            apple.reorder_playlist(playlist, before, to).await?;
        }
        Ok(())
    }

    /// Reconciles a local playlist with the Apple playlist linked through
    /// `playlists.apple_id`. The local database remains the source of truth:
    /// the selected local file is uploaded when `upload_id` and
    /// `upload_directory` are supplied, then the cloud track list is completed
    /// and its complete order is put
    /// back in the local order.
    ///
    /// Returns `false` for a playlist without a cloud link. When a local
    /// track has no cloud twin and uploading is not requested, the error is
    /// returned before any cloud mutation, so a failed sync cannot silently
    /// delete tracks from the other devices.
    pub async fn sync_local_playlist_to_apple(
        &self,
        local_playlist_id: i64,
        upload_id: Option<&str>,
        upload_directory: Option<&std::path::Path>,
    ) -> Result<bool, CatalogError> {
        let Some(apple_id) = self.db.playlist_apple_id(local_playlist_id).await? else {
            return Ok(false);
        };
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        let items = self.db.playlist_items(local_playlist_id).await?;
        let local_tracks = self.local_tracks().await?;
        let mut desired: Vec<(String, String)> = Vec::with_capacity(items.len());

        for (_, entity_id) in items {
            if local_row(&entity_id).is_some() {
                let track = local_tracks
                    .iter()
                    .find(|track| track.id.0 == entity_id)
                    .ok_or_else(|| {
                        CatalogError::NotFound(format!(
                            "brano locale {entity_id} non trovato nella libreria"
                        ))
                    })?;
                let twin = self.find_cloud_twin_resource(track).await?;
                let (_, id, kind) = match twin {
                    Some(twin) => twin,
                    None => {
                        let Some(directory) =
                            upload_directory.filter(|_| upload_id == Some(entity_id.as_str()))
                        else {
                            return Err(CatalogError::NotFound(format!(
                                "{} — {} non è ancora nella libreria cloud: caricalo prima di sincronizzare la playlist",
                                track.artist, track.title
                            )));
                        };
                        self.upload_track_to_cloud(track, directory).await?;
                        self.find_cloud_twin_resource(track).await?.ok_or_else(|| {
                            CatalogError::NotFound(format!(
                                "{} — {} è stato caricato, ma Apple non lo elenca ancora nella libreria",
                                track.artist, track.title
                            ))
                        })?
                    }
                };
                desired.push((id, kind));
                continue;
            }
            let kind = if entity_id.starts_with("i.") {
                "library-songs"
            } else {
                "songs"
            };
            desired.push((entity_id, kind.to_string()));
        }

        let resource = apple.library_playlist(&apple_id).await?;
        let current = resource.track_list().data.clone();
        let same_song = |song: &am_applemusic::SongResource, id: &str| {
            song.id == id || song.playback_id() == id
        };

        // POST is the operation Apple explicitly supports for membership.
        // The following PUT then restores the exact local order, including
        // songs that were already present on another device.
        for (id, kind) in &desired {
            if !current.iter().any(|song| same_song(song, id)) {
                apple.add_playlist_track_kind(&apple_id, id, kind).await?;
            }
        }

        // Remove only songs that are absent from the local source of truth.
        // DELETE uses mode=all, so do not issue it twice for duplicate rows.
        let mut removed = std::collections::HashSet::new();
        for song in &current {
            if removed.insert(song.id.clone()) && !desired.iter().any(|(id, _)| same_song(song, id))
            {
                apple.remove_playlist_track(&apple_id, &song.id).await?;
            }
        }

        if !desired.is_empty() {
            // Read the resources once more after POST/DELETE: Apple may
            // represent a catalog song as a library-songs entry. Reuse its
            // actual id and kind instead of guessing from the local id.
            let after = apple.library_playlist(&apple_id).await?;
            let after_tracks = after.track_list().data.clone();
            let mut ordered = Vec::with_capacity(desired.len());
            for (id, kind) in desired {
                match after_tracks.iter().find(|song| same_song(song, &id)) {
                    Some(song) => {
                        ordered.push((song.id.clone(), song.kind.clone().unwrap_or(kind)))
                    }
                    None => ordered.push((id, kind)),
                }
            }
            apple.replace_playlist_tracks(&apple_id, &ordered).await?;
        }
        Ok(true)
    }

    /// Crea una stazione Genius persistita con `AddPlaylists` DAAP.
    ///
    /// Il seed deve essere un brano della libreria: per un ID catalogo viene
    /// prima risolto il corrispondente `i.*` con le API di lettura esistenti.
    /// La chiamata modifica l'account ed è eseguita solo dal comando UI esplicito.
    pub async fn create_apple_station_native(
        &self,
        data_dir: &std::path::Path,
        track: &Track,
    ) -> Result<am_cloudsync::daap::PlaylistRef, CatalogError> {
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        let library_id = library_song_id(&apple, track.id.as_str())
            .await
            .ok_or_else(|| {
                CatalogError::NotFound(format!(
                    "brano non presente nella libreria Apple: {}",
                    track.id
                ))
            })?;
        let client = am_cloudsync::daap::DaapClient::connect(data_dir).await?;
        let before = client.snapshot().await?;
        let tracks = client.library_tracks().await?;
        let seed = tracks
            .iter()
            .find(|candidate| candidate.id == library_id)
            .ok_or_else(|| {
                CatalogError::NotFound(format!(
                    "seed DAAP non trovato nella libreria: {library_id}"
                ))
            })?;
        let name = if track.title.trim().is_empty() {
            "Stazione".to_string()
        } else {
            format!("Stazione di {}", track.title)
        };
        let mut edit = am_cloudsync::daap::AddGeniusPlaylistEdit::new(
            name.clone(),
            vec![seed.cloud_id],
            am_cloudsync::daap::native_zero_options_smart_info(),
        );
        edit.revision = before.revision;
        client.write_add_genius_playlist_edit(1, &edit).await?;
        self.daap_station_cache.lock().clear();

        let after = client.snapshot().await?;
        let previous: std::collections::HashSet<u32> = before
            .playlists
            .iter()
            .map(|playlist| playlist.cloud_id)
            .collect();
        after
            .playlists
            .iter()
            .find(|playlist| {
                playlist.kind == 3
                    && !previous.contains(&playlist.cloud_id)
                    && playlist.name == name
                    && playlist.genius_seed_cloud_ids.contains(&seed.cloud_id)
            })
            .cloned()
            .ok_or_else(|| {
                CatalogError::NotFound(
                    "la stazione DAAP non è visibile dopo AddPlaylists".to_string(),
                )
            })
    }

    /// Tag del brano sul server Apple, gli stessi che leggono gli altri
    /// dispositivi. `None` se il brano non è nella libreria dell'account.
    pub async fn cloud_track_tags(
        &self,
        data_dir: &std::path::Path,
        track_id: &str,
    ) -> Result<Option<TrackTags>, CatalogError> {
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        let client = am_cloudsync::daap::DaapClient::connect(data_dir).await?;
        let mut found = client.track_tags(track_id).await?;
        if found.is_none() {
            // Un'altra edizione dello stesso brano ha un ID di catalogo diverso.
            let library_id = library_song_id(&apple, track_id).await;
            if let Some(library_id) = library_id.filter(|id| id != track_id) {
                found = client.track_tags(&library_id).await?;
            }
        }
        if let Some(tags) = &mut found {
            if !tags.lyrics_token.is_empty() {
                tags.lyrics = track_assets::read_lyrics(&client, tags.cloud_id).await?;
            }
        }
        Ok(found)
    }

    /// Scrive sul server Apple i tag di `edit` e li rilegge: riesce solo se
    /// il server riporta davvero ogni valore inviato.
    pub async fn write_cloud_track_tags(
        &self,
        data_dir: &std::path::Path,
        edit: TrackMetadataEdit,
    ) -> Result<TrackTags, CatalogError> {
        let client = am_cloudsync::daap::DaapClient::connect(data_dir).await?;
        let request = am_cloudsync::daap::ChangeTracksEdit {
            revision: client.current_revision().await?,
            session_id: 0,
            timestamp: None,
            aj_fa: None,
            aj_fl: None,
            tracks: vec![edit.clone()],
        };
        client.write_change_tracks_edit(1, &request).await?;
        // Le stazioni leggono titolo e artista da questa copia.
        *self.daap_library_cache.lock() = None;

        // Il server può pubblicare la nuova revisione con un piccolo ritardo.
        let mut missing = Vec::new();
        for wait in [0, 2, 4] {
            tokio::time::sleep(std::time::Duration::from_secs(wait)).await;
            let tags = client
                .track_tags_by_cloud_id(edit.cloud_id)
                .await?
                .ok_or_else(|| {
                    CatalogError::NotFound("il brano non è più nella libreria Apple".to_string())
                })?;
            missing = tags.missing_from(&edit);
            if missing.is_empty() {
                return Ok(tags);
            }
        }
        Err(CatalogError::NotSynced(missing.join(", ")))
    }

    /// Carica testo e copertina personalizzati di un brano (`miid`) e
    /// controlla che il server li abbia registrati.
    pub async fn upload_cloud_track_assets(
        &self,
        data_dir: &std::path::Path,
        cloud_id: u32,
        assets: track_assets::TrackAssets,
    ) -> Result<(), CatalogError> {
        let lyrics = assets
            .lyrics
            .as_ref()
            .map(|text| track_assets::token(text.as_bytes()));
        let artwork = assets
            .artwork
            .as_ref()
            .map(|bytes| track_assets::token(bytes));
        track_assets::upload(data_dir, cloud_id, assets).await?;
        let client = am_cloudsync::daap::DaapClient::connect(data_dir).await?;
        let tags = client
            .track_tags_by_cloud_id(cloud_id)
            .await?
            .unwrap_or_default();
        let mut missing = Vec::new();
        if lyrics.is_some_and(|token| !token.eq_ignore_ascii_case(&tags.lyrics_token)) {
            missing.push("testo");
        }
        if artwork.is_some_and(|token| !token.eq_ignore_ascii_case(&tags.artwork_token)) {
            missing.push("copertina");
        }
        if missing.is_empty() {
            Ok(())
        } else {
            Err(CatalogError::NotSynced(missing.join(", ")))
        }
    }

    /// Carica la copertina di una playlist dell'account (`p.…`), che compare su
    /// tutti i dispositivi. Una playlist appena creata arriva nella libreria
    /// cloud dopo qualche secondo: la si aspetta.
    pub async fn upload_playlist_cover(
        &self,
        data_dir: &std::path::Path,
        playlist: &str,
        image: Vec<u8>,
    ) -> Result<(), CatalogError> {
        let client = am_cloudsync::daap::DaapClient::connect(data_dir).await?;
        let mut waits = [2, 4, 6, 10, 15, 20, 30].into_iter();
        let cloud_id = loop {
            let snapshot = client.snapshot().await?;
            match (native_playlist(&snapshot, playlist), waits.next()) {
                (Ok(found), _) => break found.cloud_id,
                (Err(error), None) => return Err(error),
                (Err(_), Some(wait)) => {
                    tokio::time::sleep(std::time::Duration::from_secs(wait)).await;
                }
            }
        };
        track_assets::upload_playlist_artwork(data_dir, cloud_id, image).await?;
        tracing::info!(playlist, cloud_id, "copertina della playlist caricata");
        Ok(())
    }

    /// Toglie il testo personalizzato: torna quello di Apple Music.
    pub async fn remove_cloud_track_lyrics(
        &self,
        data_dir: &std::path::Path,
        cloud_id: u32,
    ) -> Result<(), CatalogError> {
        let client = am_cloudsync::daap::DaapClient::connect(data_dir).await?;
        client
            .remove_track_asset(cloud_id, am_cloudsync::daap::TrackAssetKind::Lyrics)
            .await?;
        Ok(())
    }

    /// Scarica la copertina originale di un brano dal catalogo Apple Music.
    pub async fn catalog_artwork(&self, catalog_id: u64) -> Result<Vec<u8>, CatalogError> {
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        let song = apple.song(&catalog_id.to_string()).await?;
        let missing = || CatalogError::NotFound("copertina del catalogo".to_string());
        let artwork = song.attributes.artwork.ok_or_else(missing)?;
        let size = artwork.width.unwrap_or(1200).clamp(600, 3000);
        let url = artwork
            .url
            .replace("{w}", &size.to_string())
            .replace("{h}", &size.to_string());
        Ok(track_assets::fetch(&url).await?)
    }

    /// Stazioni Genius lette dal client DAAP nativo. La lista è in sola
    /// lettura e non crea né modifica nulla sul server.
    pub async fn apple_stations_native(
        &self,
        data_dir: &std::path::Path,
    ) -> Result<Vec<am_cloudsync::daap::PlaylistRef>, CatalogError> {
        let (_client, snapshot) = native_snapshot(data_dir).await?;
        self.daap_station_cache.lock().clear();
        Ok(snapshot.stations().cloned().collect())
    }

    /// Elimina una stazione Genius dal client DAAP nativo, usando il suo ID
    /// cloud reale. La playlist deve essere presente nel snapshot e avere
    /// `aePK = 3`; una playlist ordinaria non viene eliminata per errore.
    pub async fn delete_apple_station_native(
        &self,
        data_dir: &std::path::Path,
        playlist: &str,
    ) -> Result<(), CatalogError> {
        let (client, snapshot) = native_snapshot(data_dir).await?;
        let station = snapshot.station(playlist).cloned().ok_or_else(|| {
            CatalogError::NotFound(format!("stazione DAAP non trovata: {playlist}"))
        })?;
        let mut edit = am_cloudsync::daap::DeletePlaylistsEdit::new(station.cloud_id);
        edit.revision = snapshot.revision;
        client.write_delete_playlists_edit(1, &edit).await?;
        self.daap_station_cache.lock().remove(&station.cloud_id);
        Ok(())
    }

    /// Pins one of the account's playlists to the top of the sidebar, on
    /// Apple's servers so that every other client shows it pinned too.
    pub async fn pin_apple_playlist(&self, playlist: &str) -> Result<(), CatalogError> {
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        Ok(apple.pin_playlist(playlist).await?)
    }

    /// Takes a playlist out of the account's pins on Apple's servers.
    pub async fn unpin_apple_playlist(&self, playlist: &str) -> Result<(), CatalogError> {
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        Ok(apple.unpin_playlist(playlist).await?)
    }

    /// Who the account belongs to.
    pub async fn apple_profile(&self) -> Result<am_applemusic::AccountProfile, CatalogError> {
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        Ok(apple.profile().await?)
    }

    /// The account's pinned playlists, in pin order: each entry is the
    /// playlist id and the pin's `positionUUID`, used to move it.
    pub async fn apple_pins(&self) -> Result<Vec<(String, Option<String>)>, CatalogError> {
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        Ok(apple.library_pins().await?)
    }

    /// Moves a pinned playlist in the pin order on Apple's servers, so the
    /// new position is shared with every other client: `after` is `"top"` or
    /// the `positionUUID` of another pin.
    pub async fn move_apple_pin(&self, playlist: &str, after: &str) -> Result<(), CatalogError> {
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        Ok(apple.move_pin(playlist, after).await?)
    }

    /// Reads the pins through the native DAAP protocol used by the official
    /// desktop and iOS clients. The returned order is the server pin order.
    pub async fn apple_pins_native(
        &self,
        data_dir: &std::path::Path,
    ) -> Result<Vec<(String, Option<String>)>, CatalogError> {
        let (_client, snapshot) = native_snapshot(data_dir).await?;
        Ok(native_pin_list(&snapshot))
    }

    /// Pins a playlist with a native DAAP append edit, so iOS and the other
    /// official clients receive the same change as the desktop client.
    pub async fn pin_apple_playlist_native(
        &self,
        data_dir: &std::path::Path,
        playlist: &str,
    ) -> Result<Vec<(String, Option<String>)>, CatalogError> {
        let (client, snapshot) = native_snapshot(data_dir).await?;
        let playlist = native_playlist(&snapshot, playlist)?;
        if snapshot.pin_for(&playlist).is_some() {
            return Ok(native_pin_list(&snapshot));
        }
        let edit = am_cloudsync::daap::PinEdit::append(playlist, uuid::Uuid::new_v4().to_string());
        let updated = client
            .write_pin_edits_with_snapshot(&snapshot, &[edit])
            .await?;
        Ok(native_pin_list(&updated))
    }

    /// Removes a native DAAP pin. L'edit viene inviato anche se lo snapshot
    /// non contiene il pin: il server è idempotente e copre anche i pin REST
    /// non ancora sincronizzati in DAAP.
    pub async fn unpin_apple_playlist_native(
        &self,
        data_dir: &std::path::Path,
        playlist: &str,
    ) -> Result<Vec<(String, Option<String>)>, CatalogError> {
        let (client, snapshot) = native_snapshot(data_dir).await?;
        let playlist = native_playlist(&snapshot, playlist)?;
        let edit = am_cloudsync::daap::PinEdit::delete(playlist);
        let updated = client
            .write_pin_edits_with_snapshot(&snapshot, &[edit])
            .await?;
        Ok(native_pin_list(&updated))
    }

    /// Moves a native pin to the top or after another pin's position UUID.
    pub async fn move_apple_pin_native(
        &self,
        data_dir: &std::path::Path,
        playlist: &str,
        after: &str,
    ) -> Result<Vec<(String, Option<String>)>, CatalogError> {
        let (client, snapshot) = native_snapshot(data_dir).await?;
        let playlist = native_playlist(&snapshot, playlist)?;
        if snapshot.pin_for(&playlist).is_none() {
            return Err(CatalogError::NotFound(
                "la playlist non è pinnata nel client nativo".to_string(),
            ));
        }
        // Ogni move nativo genera un nuovo location UUID; riusare quello
        // dello snapshot farebbe ignorare l'operazione dal server.
        let edit = if after == "top" {
            am_cloudsync::daap::PinEdit::move_to_top_fresh(playlist)
        } else {
            am_cloudsync::daap::PinEdit::move_after_fresh(playlist, after)
        };
        let updated = client
            .write_pin_edits_with_snapshot(&snapshot, &[edit])
            .await?;
        Ok(native_pin_list(&updated))
    }

    /// Apple playlist details.
    /// The account's own playlists, newest first as Apple returns them.
    pub async fn library_playlists(
        &self,
        limit: u32,
    ) -> Result<Vec<am_core::Playlist>, CatalogError> {
        let Some(apple) = self.apple() else {
            return Ok(Vec::new());
        };
        let resources = apple.library_playlists(limit).await?;
        Ok(resources
            .into_iter()
            .map(|resource| playlist_from_resource(&resource))
            .collect())
    }

    async fn apple_library_song_resources(
        &self,
    ) -> Result<Vec<am_applemusic::SongResource>, CatalogError> {
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        let mut resources = Vec::new();
        let mut offset = 0u32;
        loop {
            let page = apple.library_songs(100, offset).await?;
            let count = page.data.len();
            resources.extend(page.data);
            if count < 100 {
                break;
            }
            offset = offset.saturating_add(count as u32);
        }
        Ok(resources)
    }

    /// Every song in Apple's account library, following the offset pages.
    /// The returned track id is the catalog id when Apple provides one, which
    /// is also the id accepted by the ratings endpoint.
    pub async fn apple_library_songs(&self) -> Result<Vec<Track>, CatalogError> {
        let resources = self.apple_library_song_resources().await?;
        Ok(resources.iter().map(|song| song.to_track()).collect())
    }

    /// Positive ratings among a previously fetched account library. Apple has
    /// no favourites listing endpoint: ratings are requested in batches for
    /// both catalog and library-song resource kinds, and `1` means favourite.
    pub async fn apple_favourites_from_library(
        &self,
        library: &[Track],
    ) -> Result<Vec<Track>, CatalogError> {
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        let mut favourites: Vec<Track> = Vec::new();
        for batch in library.chunks(50) {
            let ids: Vec<String> = batch.iter().map(|track| track.id.0.clone()).collect();
            if ids.is_empty() {
                continue;
            }
            let ratings = apple.song_ratings(&ids).await?;
            for rating in ratings["data"].as_array().into_iter().flatten() {
                if rating["attributes"]["rating"].as_i64() != Some(1) {
                    continue;
                }
                let Some(id) = rating["id"].as_str() else {
                    continue;
                };
                if let Some(track) = library.iter().find(|track| track.id.0 == id) {
                    if !favourites.iter().any(|item| item.id == track.id) {
                        favourites.push(track.clone());
                    }
                }
            }
        }
        Ok(favourites)
    }

    /// Changes the Apple rating of a catalog or library song.
    pub async fn set_apple_favourite(&self, id: &str, favourite: bool) -> Result<(), CatalogError> {
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        Ok(apple.set_favourite(id, favourite).await?)
    }

    pub async fn set_apple_favourite_artist(
        &self,
        id: &str,
        favourite: bool,
    ) -> Result<(), CatalogError> {
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        Ok(apple.set_favourite_artist(id, favourite).await?)
    }

    pub async fn apple_playlist(
        &self,
        id: &str,
    ) -> Result<(am_core::Playlist, Vec<Track>), CatalogError> {
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        let resource = apple.playlist(id).await?;
        let playlist = playlist_from_resource(&resource);
        let tracks = resource
            .track_list()
            .data
            .iter()
            .map(|s| s.to_track())
            .collect();
        Ok((playlist, tracks))
    }

    /// First hundred tracks and the following page, for progressive display.
    pub async fn apple_playlist_first_page(
        &self,
        id: &str,
    ) -> Result<(am_core::Playlist, Vec<Track>, Option<String>), CatalogError> {
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        let resource = apple.playlist_first_page(id).await?;
        let playlist = playlist_from_resource(&resource);
        let page = resource.track_list();
        let tracks = page.data.iter().map(|song| song.to_track()).collect();
        let next = page.next.clone();
        Ok((playlist, tracks, next))
    }

    /// The following block of track pages, up to `total` tracks. `personal` selects
    /// the account credentials required by library playlists; catalog playlists use
    /// the public developer token.
    pub async fn apple_playlist_track_block(
        &self,
        next: &str,
        total: Option<u32>,
        personal: bool,
    ) -> Result<(Vec<Track>, Option<String>), CatalogError> {
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        let page = apple.playlist_track_block(next, total, personal).await?;
        let tracks = page.data.iter().map(|song| song.to_track()).collect();
        Ok((tracks, page.next))
    }

    /// Favourites of one kind, local only. Apple favourites are mirrored by the caller.
    pub async fn favourites(&self, kind: &str) -> Result<Vec<String>, CatalogError> {
        Ok(self.db.favourites(kind).await?)
    }

    /// Toggles a favourite locally.
    pub async fn toggle_favourite(&self, kind: &str, id: &str) -> Result<bool, CatalogError> {
        let current = self.db.is_favourite(kind, id).await?;
        self.db.set_favourite(kind, id, !current).await?;
        Ok(!current)
    }

    /// Records a play for history.
    pub async fn record_play(
        &self,
        kind: &str,
        id: &str,
        ms: u64,
        completed: bool,
    ) -> Result<(), CatalogError> {
        Ok(self.db.record_play(kind, id, ms, completed).await?)
    }

    /// Recently played ids.
    pub async fn recent(&self, kind: &str, limit: u32) -> Result<Vec<String>, CatalogError> {
        Ok(self.db.recent_ids(kind, limit).await?)
    }

    /// Timed lyrics for an Apple song, as LRC text.
    pub async fn lyrics(
        &self,
        song_id: &str,
    ) -> Result<Vec<am_applemusic::lyrics::LyricLine>, CatalogError> {
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        let mut body = apple.lyrics(song_id).await?;
        if let Some(ttml) = body.ttml.take() {
            let lines = am_applemusic::lyrics::parse_ttml(&ttml);
            if !lines.is_empty() {
                return Ok(lines);
            }
            // The word-by-word document was unreadable: use the line-by-line one.
            tracing::warn!(song_id, "TTML dei testi senza righe; uso i testi a righe");
            body = apple.line_lyrics(song_id).await?;
        }
        if let Some(ttml) = body.ttml.take() {
            let lines = am_applemusic::lyrics::parse_ttml(&ttml);
            if !lines.is_empty() {
                return Ok(lines);
            }
        }
        let lines: Vec<am_applemusic::lyrics::LyricLine> = body
            .lines
            .into_iter()
            .filter(|l| !l.text.trim().is_empty())
            .map(|l| am_applemusic::lyrics::LyricLine {
                begin: l.begin.unwrap_or(0.0),
                end: l.end,
                text: l.text,
                ..Default::default()
            })
            .collect();
        Ok(lines)
    }
}

/// Builds a page from a DAAP station's cloud IDs.
///
/// The server returns the whole container and ignores offset/limit. A Genius
/// container can nevertheless remain finite: when the same IDs are returned
/// again, rotate the cached list instead of ending the station. Small lists
/// advance by one row; larger lists advance by a whole page, as the local
/// station provider does. Windows without a library match are skipped so a
/// missing metadata row cannot hide later playable tracks.
fn daap_station_page_from_ids(
    ids: &[u32],
    library: &[am_cloudsync::daap::DaapTrackRef],
    mut cursor: usize,
) -> am_applemusic::home::StationPage {
    if ids.is_empty() {
        return am_applemusic::home::StationPage {
            tracks: Vec::new(),
            next: None,
        };
    }
    let count = DAAP_STATION_PAGE_SIZE.min(ids.len());
    let step = if count == ids.len() { 1 } else { count };
    let windows = ids.len().div_ceil(step);
    for _ in 0..windows {
        let start = cursor % ids.len();
        let tracks: Vec<_> = (0..count)
            .filter_map(|index| {
                let cloud_id = ids[(start + index) % ids.len()];
                library
                    .iter()
                    .find(|track| track.cloud_id == cloud_id)
                    .map(daap_track_to_track)
            })
            .collect();
        if !tracks.is_empty() {
            return am_applemusic::home::StationPage {
                tracks,
                next: Some(cursor.saturating_add(step).to_string()),
            };
        }
        cursor = cursor.saturating_add(step);
    }
    am_applemusic::home::StationPage {
        tracks: Vec::new(),
        next: None,
    }
}

fn daap_track_to_track(track: &am_cloudsync::daap::DaapTrackRef) -> Track {
    Track {
        id: Id::new(track.id.clone()),
        title: track.name.clone(),
        artist: track.artist.clone(),
        album: track.album.clone(),
        album_id: None,
        artist_id: None,
        artwork: None,
        duration_ms: track.duration_ms,
        disc_number: track.disc_number,
        track_number: track.track_number,
        qualities: Vec::new(),
        has_lyrics: false,
        is_favourite: false,
        info: Default::default(),
    }
}

/// The `i.*` id of a song in the account's library, `None` if it is not there.
async fn library_song_id(apple: &AppleClient, track_id: &str) -> Option<String> {
    if track_id.starts_with("i.") {
        return Some(track_id.to_string());
    }
    apple.library_id_for_catalog(track_id).await
}

/// The tags of every song of the account's library, with the ids it has.
pub async fn library_tags(
    data_dir: &std::path::Path,
) -> Result<Vec<(Vec<String>, TrackTags)>, CatalogError> {
    let client = am_cloudsync::daap::DaapClient::connect(data_dir).await?;
    Ok(client.library_tags().await?)
}

async fn native_snapshot(
    data_dir: &std::path::Path,
) -> Result<
    (
        am_cloudsync::daap::DaapClient,
        am_cloudsync::daap::DaapSnapshot,
    ),
    CatalogError,
> {
    let client = am_cloudsync::daap::DaapClient::connect(data_dir).await?;
    let snapshot = client.snapshot().await?;
    Ok((client, snapshot))
}

fn native_playlist(
    snapshot: &am_cloudsync::daap::DaapSnapshot,
    id: &str,
) -> Result<am_cloudsync::daap::PlaylistRef, CatalogError> {
    snapshot
        .playlist(id)
        .cloned()
        .ok_or_else(|| CatalogError::NotFound(format!("playlist DAAP non trovata: {id}")))
}

fn native_pin_list(snapshot: &am_cloudsync::daap::DaapSnapshot) -> Vec<(String, Option<String>)> {
    snapshot
        .pins
        .iter()
        .filter_map(|pin| {
            snapshot
                .playlists
                .iter()
                .find(|playlist| playlist.cloud_id == pin.cloud_id)
                .map(|playlist| (playlist.id.clone(), Some(pin.position_uuid.clone())))
        })
        .collect()
}

fn playlist_from_resource(resource: &am_applemusic::PlaylistResource) -> am_core::Playlist {
    am_core::Playlist {
        id: Id::new(resource.id.clone()),
        name: resource.attributes.name.clone(),
        description: resource
            .attributes
            .description
            .as_ref()
            .map(|d| d.text().to_string()),
        artwork: resource.attributes.artwork.as_ref().map(|a| a.to_artwork()),
        track_count: resource.attributes.track_count,
        curator: resource.attributes.curator_name.clone(),
        modified: resource
            .attributes
            .last_modified_date
            .clone()
            .or_else(|| resource.attributes.date_added.clone()),
        copyright: resource.attributes.copyright.clone(),
        editable: resource.attributes.can_edit,
    }
}

fn tier_of(row: &LocalTrack) -> QualityTier {
    QualityTier::from_source(Some(&am_core::SourceQuality::new(
        row.codec,
        row.sample_kind,
        row.sample_rate,
        match row.channels {
            1 => am_core::ChannelLayout::Mono,
            2 => am_core::ChannelLayout::Stereo,
            n => am_core::ChannelLayout::Multi(n),
        },
    )))
}

/// A cover stored on this computer, addressed like the remote ones.
fn file_artwork(path: &String) -> am_core::Artwork {
    am_core::Artwork {
        url_template: format!("file:{path}"),
        width: None,
        height: None,
    }
}

fn local_to_track(row: &LocalTrack, cover: Option<&String>) -> Track {
    Track {
        id: Id::new(format!("local:{}", row.id)),
        title: row.title.clone(),
        artist: row.artist.clone(),
        album: row.album.clone(),
        album_id: None,
        artist_id: None,
        artwork: cover.map(file_artwork),
        duration_ms: row.duration_ms,
        disc_number: row.disc_number,
        track_number: row.track_number,
        qualities: vec![am_core::SourceQuality::new(
            row.codec,
            row.sample_kind,
            row.sample_rate,
            match row.channels {
                1 => am_core::ChannelLayout::Mono,
                2 => am_core::ChannelLayout::Stereo,
                n => am_core::ChannelLayout::Multi(n),
            },
        )],
        has_lyrics: false,
        is_favourite: false,
        info: Default::default(),
    }
}

/// Whether a track id refers to a local row.
pub fn is_local(id: &str) -> bool {
    id.starts_with("local:")
}

/// Among `found`, the video of `track`: the real one before those that only
/// show its words or a concert.
fn video_of(
    track: &Track,
    found: Vec<am_applemusic::home::HomeItem>,
) -> Option<am_applemusic::home::HomeItem> {
    let plain = |text: &str| -> String {
        let letters = text.chars().filter(|c| c.is_alphanumeric());
        letters.flat_map(char::to_lowercase).collect()
    };
    let name = song_name(&track.title);
    let artist = plain(&track.artist);
    let other = |title: &str| {
        let title = title.to_lowercase();
        let marks = ["lyric", "live", "visualizer", "behind", "making", "teaser"];
        marks.iter().filter(|mark| title.contains(**mark)).count()
    };
    found
        .into_iter()
        .filter(|video| {
            let by = plain(&video.subtitle);
            let same = !by.is_empty() && (artist.contains(&by) || by.contains(&artist));
            same && !artist.is_empty() && song_name(&video.title) == name
        })
        .min_by_key(|video| other(&video.title))
}

fn same_title_and_artist(left: &Track, right: &Track) -> bool {
    left.title.to_lowercase() == right.title.to_lowercase()
        && left.artist.to_lowercase() == right.artist.to_lowercase()
}

/// A title without what tells one version of a song from another: "Billie Jean
/// (Instrumental) [2012 Remaster]" and "Billie Jean - Live" are "billiejean".
fn song_name(title: &str) -> String {
    let mut depth = 0u32;
    let mut plain = String::with_capacity(title.len());
    for c in title.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            _ if depth == 0 => plain.push(c),
            _ => {}
        }
    }
    let lower = plain.to_lowercase();
    let end = [" - ", " – ", " feat. ", " ft. "]
        .iter()
        .filter_map(|mark| lower.find(mark))
        .min()
        .unwrap_or(lower.len());
    let letters = |text: &str| -> String { text.chars().filter(|c| c.is_alphanumeric()).collect() };
    let name = letters(&lower[..end]);
    if name.is_empty() {
        letters(&title.to_lowercase())
    } else {
        name
    }
}

/// Whether two titles are of the same song, whatever the version.
pub fn same_song(left: &str, right: &str) -> bool {
    song_name(left) == song_name(right)
}

/// Versions nobody means when asking for songs like another one.
fn is_makeshift(title: &str) -> bool {
    const MARKS: [&str; 9] = [
        "instrumental",
        "strumentale",
        "karaoke",
        "acapella",
        "a cappella",
        "sped up",
        "slowed",
        "nightcore",
        "tribute",
    ];
    let title = title.to_lowercase();
    MARKS.iter().any(|mark| title.contains(mark))
}

/// "Hip-Hop/Rap", "Hip-hop" and "Rap" name one genre.
fn same_genre(left: Option<&str>, right: Option<&str>) -> bool {
    let parts = |genre: &str| -> Vec<String> {
        genre
            .split('/')
            .map(|part| part.trim().to_lowercase())
            .collect()
    };
    match (left, right) {
        (Some(left), Some(right)) => {
            let right = parts(right);
            parts(left).iter().any(|part| right.contains(part))
        }
        _ => false,
    }
}

/// The songs to play after `seed`, out of what Apple proposes.
fn pick_similar(seed: &Track, proposed: Vec<Track>) -> Vec<Track> {
    const WANTED: usize = 15;
    /// Songs by one artist, `seed`'s own included.
    const EACH: usize = 2;
    let mut names = vec![song_name(&seed.title)];
    let mut artists: HashMap<String, usize> = HashMap::new();
    let genre = seed.info.genre.as_deref();
    let (alike, others): (Vec<Track>, Vec<Track>) = proposed
        .into_iter()
        .filter(|track| track.id != seed.id && !is_makeshift(&track.title))
        .partition(|track| same_genre(genre, track.info.genre.as_deref()));
    let mut picked = Vec::with_capacity(WANTED);
    for track in alike.into_iter().chain(others) {
        if picked.len() == WANTED {
            break;
        }
        let name = song_name(&track.title);
        // "A, B & C" counts for A.
        let artist = track.artist.to_lowercase();
        let artist = artist.split([',', '&']).next().unwrap_or_default().trim();
        let count = artists.entry(artist.to_string()).or_default();
        if *count == EACH || names.contains(&name) {
            continue;
        }
        *count += 1;
        names.push(name);
        picked.push(track);
    }
    picked
}

/// Numeric local row id, if any.
pub fn local_row(id: &str) -> Option<i64> {
    id.strip_prefix("local:")?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use am_core::{Codec, SampleKind};

    async fn seeded() -> Catalog {
        let db = Db::open_memory().await.expect("db");
        for (title, artist, album) in [
            ("Alpha", "One", "First"),
            ("Beta", "Two", "Second"),
            ("Gamma", "One", "First"),
        ] {
            db.upsert_local_track(&LocalTrack {
                id: 0,
                path: format!("/m/{title}.flac"),
                title: title.into(),
                artist: artist.into(),
                album: album.into(),
                album_artist: None,
                track_number: None,
                disc_number: None,
                year: None,
                genre: None,
                duration_ms: Some(1000),
                codec: Codec::Flac,
                sample_kind: SampleKind::S24,
                sample_rate: 96_000,
                channels: 2,
                bitrate: None,
                size_bytes: 100,
            })
            .await
            .expect("insert");
        }
        Catalog::new(db, None)
    }

    #[test]
    fn the_real_video_of_a_song_comes_first() {
        let video = |title: &str, artist: &str| am_applemusic::home::HomeItem {
            kind: am_applemusic::home::ItemKind::Link,
            id: format!("{title} by {artist}"),
            title: title.into(),
            subtitle: artist.into(),
            artwork: None,
            motion: None,
        };
        let found = vec![
            video("Laugh Now Cry Later (Lyric Video)", "Drake"),
            video("Laugh Now Cry Later", "Someone Else"),
            video("Laugh Now", "Drake"),
            video("Laugh Now Cry Later (feat. Lil Durk)", "Drake"),
        ];
        let mut song: Track = serde_json::from_value(serde_json::json!({
            "id": "1", "title": "Laugh Now Cry Later (feat. Lil Durk)",
            "artist": "Drake & Lil Durk", "album": "", "qualities": [],
            "has_lyrics": false, "is_favourite": false, "album_id": null, "artist_id": null,
            "artwork": null, "duration_ms": null, "disc_number": null, "track_number": null
        }))
        .expect("track");
        let chosen = video_of(&song, found.clone()).expect("a video");
        assert_eq!(chosen.id, "Laugh Now Cry Later (feat. Lil Durk) by Drake");
        song.title = "God's Plan".into();
        assert!(video_of(&song, found).is_none());
    }

    #[tokio::test]
    async fn search_matches_title_and_artist() {
        let catalog = seeded().await;
        let results = catalog.search("one", 10).await.expect("search");
        assert_eq!(results.tracks.len(), 2);
        let by_title = catalog.search("beta", 10).await.expect("search");
        assert_eq!(by_title.tracks.len(), 1);
    }

    #[tokio::test]
    async fn empty_search_returns_nothing() {
        let catalog = seeded().await;
        assert!(catalog
            .search("   ", 10)
            .await
            .expect("search")
            .tracks
            .is_empty());
    }

    #[tokio::test]
    async fn albums_are_grouped_and_deduped() {
        let catalog = seeded().await;
        let albums = catalog.local_albums().await.expect("albums");
        assert_eq!(albums.len(), 2);
    }

    #[tokio::test]
    async fn album_tracks_filter() {
        let catalog = seeded().await;
        let tracks = catalog.local_album_tracks("First").await.expect("tracks");
        assert_eq!(tracks.len(), 2);
    }

    #[tokio::test]
    async fn apple_operations_need_a_connection() {
        let catalog = seeded().await;
        assert!(matches!(
            catalog.apple_album("1").await,
            Err(CatalogError::NotConnected)
        ));
    }

    #[tokio::test]
    async fn create_station_uses_the_deterministic_catalog_resource() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("test server");
        let address = listener.local_addr().expect("server address");
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("connection");
            let mut buffer = [0u8; 8192];
            let read = socket.read(&mut buffer).await.expect("request");
            let request = String::from_utf8_lossy(&buffer[..read]).into_owned();
            let body = serde_json::json!({"data": [{
                "id": "ra.6835545002",
                "type": "stations",
                "attributes": {
                    "name": "Stazione Purosangue",
                    "kind": "songSeeded",
                    "playParams": {"stationHash": "station-hash"}
                }
            }]})
            .to_string();
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(), body
            );
            socket
                .write_all(response.as_bytes())
                .await
                .expect("response");
            request
        });
        let client = AppleClient::new(am_applemusic::ClientConfig {
            host: format!("http://{address}"),
            timeout: std::time::Duration::from_secs(2),
            ..Default::default()
        })
        .expect("client");
        client.set_credentials(am_applemusic::auth::Credentials::new("developer"));
        client.set_user_token("user");
        let catalog = Catalog::new(
            Db::open_memory().await.expect("db"),
            Some(std::sync::Arc::new(client)),
        );
        let track = domain_track("6835545002", "Purosangue", "Artist", Some(1000));
        let details = tokio::time::timeout(
            std::time::Duration::from_secs(3),
            catalog.apple_station_for_track(&track),
        )
        .await
        .expect("station timeout")
        .expect("station details");
        assert_eq!(details.id, "ra.6835545002");
        assert_eq!(details.name, "Stazione Purosangue");
        let request = server.await.expect("server task");
        assert!(request.starts_with("GET /v1/catalog/us/stations/ra.6835545002?"));
        assert!(!request.contains("/continuous"));
        assert!(!request.contains("/library"));
    }

    #[test]
    fn similar_songs_are_other_songs_of_the_genre() {
        let song = |id: &str, title: &str, artist: &str, genre: &str| {
            let mut track = domain_track(id, title, artist, None);
            track.info.genre = Some(genre.into());
            track
        };
        let seed = song("1", "Billie Jean", "Michael Jackson", "Pop");
        let picked = pick_similar(
            &seed,
            vec![
                song("2", "Billie Jean (Instrumental)", "Michael Jackson", "Pop"),
                song("3", "Billie Jean - Live", "Altri", "Pop"),
                song("4", "BILLIE JEAN [2012 Remaster]", "Michael Jackson", "Pop"),
                song("5", "HUMBLE.", "Kendrick Lamar", "Hip-Hop/Rap"),
                song("6", "Thriller (Karaoke Version)", "Altri", "Pop"),
                song("7", "Purple Rain", "Prince & The Revolution", "Pop"),
                song("8", "Purple Rain (Live)", "Altri", "Pop"),
                song("9", "Kiss", "Prince", "Pop"),
                song("10", "1999", "Prince", "Pop"),
            ],
        );
        let ids: Vec<&str> = picked.iter().map(|track| track.id.as_str()).collect();
        assert_eq!(ids, ["7", "9", "5"]);
        assert!(same_genre(Some("Hip-hop"), Some("Hip-Hop/Rap")));
        // A title all in brackets still has a name.
        assert!(!same_song("(One)", "(Two)"));
        assert!(same_song(
            "(I Can't Get No) Satisfaction",
            "Satisfaction - Mono"
        ));
    }

    #[tokio::test]
    async fn favourites_toggle() {
        let catalog = seeded().await;
        assert!(catalog
            .toggle_favourite("apple", "9")
            .await
            .expect("toggle"));
        assert_eq!(
            catalog.favourites("apple").await.expect("list"),
            vec!["9".to_string()]
        );
        assert!(!catalog
            .toggle_favourite("apple", "9")
            .await
            .expect("toggle"));
    }

    #[tokio::test]
    async fn apple_favourites_use_only_positive_catalog_ratings() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("test server");
        let address = listener.local_addr().expect("server address");
        let server = tokio::spawn(async move {
            let mut requests = Vec::new();
            for _ in 0..2 {
                let (mut socket, _) = listener.accept().await.expect("connection");
                let mut buffer = [0u8; 4096];
                let read = socket.read(&mut buffer).await.expect("request");
                let request = String::from_utf8_lossy(&buffer[..read]).into_owned();
                let body = if request.contains("library-songs") {
                    r#"{"data":[{"id":"i.custom","attributes":{"rating":1}}]}"#
                } else {
                    r#"{"data":[
                        {"id":"101","attributes":{"rating":1}},
                        {"id":"102","attributes":{"rating":-1}}
                    ]}"#
                }
                .to_string();
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                socket
                    .write_all(response.as_bytes())
                    .await
                    .expect("response");
                requests.push(request);
            }
            requests
        });
        let client = AppleClient::new(am_applemusic::ClientConfig {
            host: format!("http://{address}"),
            ..Default::default()
        })
        .expect("client");
        client.set_credentials(am_applemusic::auth::Credentials::new("developer"));
        client.set_user_token("user");
        let catalog = Catalog::new(
            Db::open_memory().await.expect("db"),
            Some(std::sync::Arc::new(client)),
        );
        let track = |id: &str| Track {
            id: Id::new(id),
            title: id.into(),
            artist: "Artist".into(),
            album: "Album".into(),
            album_id: None,
            artist_id: None,
            artwork: None,
            duration_ms: Some(1_000),
            disc_number: None,
            track_number: None,
            qualities: Vec::new(),
            has_lyrics: false,
            is_favourite: false,
            info: Default::default(),
        };
        let library = vec![track("101"), track("102"), track("i.custom")];
        let favourites = catalog
            .apple_favourites_from_library(&library)
            .await
            .expect("favourites");
        assert_eq!(favourites.len(), 2);
        assert!(favourites.iter().any(|track| track.id.0 == "101"));
        assert!(favourites.iter().any(|track| track.id.0 == "i.custom"));
        let requests = server.await.expect("server task");
        assert!(requests[0].starts_with("GET /v1/me/ratings/songs?"));
        assert!(requests[0].contains("101"));
        assert!(requests[0].contains("102"));
        assert!(!requests[0].contains("i.custom"));
        assert!(requests[1].starts_with("GET /v1/me/ratings/library-songs?"));
        assert!(requests[1].contains("i.custom"));
    }

    #[tokio::test]
    async fn linked_local_playlist_is_reconciled_with_apple() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        fn playlist(ids: &[&str]) -> String {
            let tracks = ids
                .iter()
                .map(|id| format!(r#"{{"id":"{id}","type":"songs"}}"#))
                .collect::<Vec<_>>()
                .join(",");
            format!(
                r#"{{"data":[{{"id":"p.1","attributes":{{"name":"Mix","tracks":{{"data":[{tracks}]}}}}}}]}}"#
            )
        }

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("test server");
        let address = listener.local_addr().expect("server address");
        let server = tokio::spawn(async move {
            let mut requests = Vec::new();
            for index in 0..4 {
                let (mut socket, _) = listener.accept().await.expect("connection");
                let mut buffer = [0u8; 8192];
                let read = socket.read(&mut buffer).await.expect("request");
                let request = String::from_utf8_lossy(&buffer[..read]).into_owned();
                let body = match index {
                    0 => playlist(&["101"]),
                    2 => playlist(&["101", "102"]),
                    _ => String::new(),
                };
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                socket
                    .write_all(response.as_bytes())
                    .await
                    .expect("response");
                requests.push(request);
            }
            requests
        });

        let db = Db::open_memory().await.expect("db");
        let row = db.create_playlist("Mix", None).await.expect("playlist");
        db.set_playlist_apple_id(row, "p.1")
            .await
            .expect("cloud link");
        db.append_playlist_item(row, "track", "101")
            .await
            .expect("first item");
        db.append_playlist_item(row, "track", "102")
            .await
            .expect("second item");
        let client = AppleClient::new(am_applemusic::ClientConfig {
            host: format!("http://{address}"),
            ..Default::default()
        })
        .expect("client");
        client.set_credentials(am_applemusic::auth::Credentials::new("developer"));
        client.set_user_token("user");
        let catalog = Catalog::new(db, Some(std::sync::Arc::new(client)));

        let synced = tokio::time::timeout(
            std::time::Duration::from_secs(10),
            catalog.sync_local_playlist_to_apple(row, None, None),
        )
        .await
        .expect("sync timeout")
        .expect("sync");
        assert!(synced);
        let requests = tokio::time::timeout(std::time::Duration::from_secs(10), server)
            .await
            .expect("server timeout")
            .expect("server task");
        assert!(requests[0].starts_with("GET /v1/me/library/playlists/p.1?"));
        assert!(requests[1].starts_with("POST /v1/me/library/playlists/p.1/tracks"));
        assert!(requests[1].contains("102"));
        assert!(requests[2].starts_with("GET /v1/me/library/playlists/p.1?"));
        assert!(requests[3].starts_with("PUT /v1/me/library/playlists/p.1/tracks"));
        assert!(
            requests[3].find("101").expect("first song")
                < requests[3].find("102").expect("second song")
        );
    }

    /// What follows a few searched songs, with the saved session.
    #[tokio::test]
    #[ignore = "needs a signed-in account and the network"]
    async fn read_live_similar_songs() {
        let session = std::env::var("AM_SESSION").expect("AM_SESSION");
        let session = am_applemusic::SessionStore::new(session)
            .load()
            .expect("session");
        let client = AppleClient::new(am_applemusic::ClientConfig {
            storefront: am_core::Storefront::new(session.storefront.clone().expect("storefront")),
            language: "it".to_string(),
            ..Default::default()
        })
        .expect("client");
        client.set_credentials(session.credentials());
        client
            .ensure_token(std::time::Duration::from_secs(600))
            .await
            .expect("token");
        let db = Db::open_memory().await.expect("db");
        let catalog = Catalog::new(db, Some(Arc::new(client)));
        for term in [
            "billie jean",
            "ti ricordi sfera ebbasta",
            "blinding lights",
            "espresso",
        ] {
            let sections = catalog
                .apple()
                .expect("apple")
                .search_page(term)
                .await
                .expect("search");
            let seed = sections
                .into_iter()
                .flat_map(|section| section.items)
                .find_map(|item| item.track)
                .expect("song");
            println!("{} - {} [{:?}]", seed.title, seed.artist, seed.info.genre);
            let page = catalog.similar_songs(&seed).await.expect("similar");
            for track in &page.tracks {
                assert!(!same_song(&track.title, &seed.title));
                println!(
                    "    {} - {} [{:?}]",
                    track.title, track.artist, track.info.genre
                );
            }
            assert!(page.tracks.len() >= 8);
        }
    }

    fn domain_track(id: &str, title: &str, artist: &str, duration_ms: Option<u64>) -> Track {
        Track {
            id: Id::new(id),
            title: title.into(),
            artist: artist.into(),
            album: "Album".into(),
            album_id: None,
            artist_id: None,
            artwork: None,
            duration_ms,
            disc_number: None,
            track_number: None,
            qualities: Vec::new(),
            has_lyrics: false,
            is_favourite: false,
            info: Default::default(),
        }
    }

    #[test]
    fn cloud_twin_matching_handles_custom_metadata() {
        let local = domain_track("local:19", "Custom", "Artist", Some(180_864));
        let mut cloud = domain_track("i.custom", "Custom", "", Some(180_864));
        assert!(Catalog::cloud_twin_matches(&cloud, &local));

        cloud.duration_ms = Some(180_000);
        assert!(Catalog::cloud_twin_matches(&cloud, &local));
        cloud.duration_ms = Some(190_000);
        assert!(!Catalog::cloud_twin_matches(&cloud, &local));

        // A library-only custom song can have different or missing artist
        // metadata, but its title and duration still identify the twin.
        cloud.duration_ms = Some(180_864);
        cloud.artist = "Different".into();
        assert!(Catalog::cloud_twin_matches(&cloud, &local));

        // The same fallback must not match an unrelated catalog song.
        let catalog = domain_track("123", "Custom", "Different", Some(180_864));
        assert!(!Catalog::cloud_twin_matches(&catalog, &local));
        let same_artist = domain_track("123", "Custom", "Artist", Some(190_000));
        assert!(!Catalog::cloud_twin_matches(&same_artist, &local));
    }

    #[tokio::test]
    async fn cloud_twin_lookup_follows_all_library_pages() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("test server");
        let address = listener.local_addr().expect("server address");
        let server = tokio::spawn(async move {
            let mut requests = Vec::new();
            for page in 0..2 {
                let (mut socket, _) = listener.accept().await.expect("connection");
                let mut buffer = [0u8; 8192];
                let read = socket.read(&mut buffer).await.expect("request");
                let request = String::from_utf8_lossy(&buffer[..read]).into_owned();
                let data: Vec<serde_json::Value> = if page == 0 {
                    (0..100)
                        .map(|index| {
                            serde_json::json!({
                                "id": index.to_string(),
                                "type": "songs",
                                "attributes": {
                                    "name": format!("Other {index}"),
                                    "artistName": "Other",
                                    "durationInMillis": 1000
                                }
                            })
                        })
                        .collect()
                } else {
                    vec![serde_json::json!({
                        "id": "i.custom",
                        "type": "library-songs",
                        "attributes": {
                            "name": "Custom",
                            "artistName": "",
                            "durationInMillis": 180864
                        }
                    })]
                };
                let body = serde_json::json!({ "data": data }).to_string();
                let response = format!(
                    "HTTP/1.1 200 OK
Content-Type: application/json
Content-Length: {}
Connection: close

{}",
                    body.len(),
                    body
                );
                socket
                    .write_all(response.as_bytes())
                    .await
                    .expect("response");
                requests.push(request);
            }
            requests
        });
        let client = AppleClient::new(am_applemusic::ClientConfig {
            host: format!("http://{address}"),
            ..Default::default()
        })
        .expect("client");
        client.set_credentials(am_applemusic::auth::Credentials::new("developer"));
        client.set_user_token("user");
        let catalog = Catalog::new(
            Db::open_memory().await.expect("db"),
            Some(std::sync::Arc::new(client)),
        );
        let local = domain_track("local:19", "Custom", "Artist", Some(180_864));
        let found = catalog
            .find_cloud_twin(&local)
            .await
            .expect("lookup")
            .expect("twin on second page");
        assert_eq!(found.id.0, "i.custom");
        let requests = server.await.expect("server task");
        assert_eq!(requests.len(), 2);
        assert!(requests[1].contains("offset=100"));
    }

    #[tokio::test]
    async fn custom_removal_deletes_cloud_twin_before_local_row() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let local_catalog = seeded().await;
        let db = local_catalog.db().clone();
        let local = local_catalog
            .local_tracks()
            .await
            .expect("local tracks")
            .into_iter()
            .find(|track| track.title == "Alpha")
            .expect("Alpha");
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("test server");
        let address = listener.local_addr().expect("server address");
        let server = tokio::spawn(async move {
            let mut requests = Vec::new();
            for step in 0..2 {
                let (mut socket, _) = listener.accept().await.expect("connection");
                let mut buffer = [0u8; 8192];
                let read = socket.read(&mut buffer).await.expect("request");
                requests.push(String::from_utf8_lossy(&buffer[..read]).into_owned());
                let response = if step == 0 {
                    let body = serde_json::json!({"data": [{
                        "id": "i.custom",
                        "type": "library-songs",
                        "attributes": {
                            "name": "Alpha",
                            "artistName": "One",
                            "durationInMillis": 1000
                        }
                    }]})
                    .to_string();
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(), body
                    )
                } else {
                    "HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_string()
                };
                socket
                    .write_all(response.as_bytes())
                    .await
                    .expect("response");
            }
            requests
        });
        let client = AppleClient::new(am_applemusic::ClientConfig {
            host: format!("http://{address}"),
            ..Default::default()
        })
        .expect("client");
        client.set_credentials(am_applemusic::auth::Credentials::new("developer"));
        client.set_user_token("user");
        let catalog = Catalog::new(db, Some(std::sync::Arc::new(client)));

        catalog
            .remove_track_from_library(&local)
            .await
            .expect("remove custom track");
        assert_eq!(catalog.db().local_track_count().await.expect("count"), 2);

        let requests = server.await.expect("server task");
        assert!(requests[0].starts_with("GET /v1/me/library/songs?"));
        assert!(requests[1].starts_with("DELETE /v1/me/library/songs/i.custom "));
    }

    #[tokio::test]
    async fn local_removal_preserves_the_audio_file() {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../am-audio/tests/assets/upload.mp3");
        let db = Db::open_memory().await.expect("db");
        db.upsert_local_track(&LocalTrack {
            id: 0,
            path: path.to_string_lossy().into_owned(),
            title: "Custom".into(),
            artist: "Artist".into(),
            album: "Album".into(),
            album_artist: None,
            track_number: None,
            disc_number: None,
            year: None,
            genre: None,
            duration_ms: Some(1000),
            codec: Codec::Flac,
            sample_kind: SampleKind::S24,
            sample_rate: 44_100,
            channels: 2,
            bitrate: None,
            size_bytes: 100,
        })
        .await
        .expect("insert");
        let catalog = Catalog::new(db, None);
        let local = catalog
            .local_tracks()
            .await
            .expect("local tracks")
            .into_iter()
            .find(|track| track.title == "Custom")
            .expect("custom");

        catalog
            .remove_track_from_library(&local)
            .await
            .expect("remove local track");
        assert!(path.exists(), "the audio file must not be deleted");
        assert_eq!(catalog.db().local_track_count().await.expect("count"), 0);
    }

    fn daap_refs(ids: &[u32]) -> Vec<am_cloudsync::daap::DaapTrackRef> {
        ids.iter()
            .map(|cloud_id| am_cloudsync::daap::DaapTrackRef {
                id: format!("i.{cloud_id}"),
                name: format!("Song {cloud_id}"),
                artist: "Artist".into(),
                album: "Album".into(),
                duration_ms: Some(1_000),
                disc_number: None,
                track_number: None,
                cloud_id: *cloud_id,
            })
            .collect()
    }

    #[test]
    fn daap_station_pages_rotate_instead_of_ending() {
        let ids = vec![1, 2, 3, 4, 5];
        let library = daap_refs(&ids);
        let first = daap_station_page_from_ids(&ids, &library, 0);
        assert_eq!(first.tracks.len(), ids.len());
        assert_eq!(first.next.as_deref(), Some("1"));

        let second = daap_station_page_from_ids(&ids, &library, 1);
        assert_eq!(second.tracks[0].id.as_str(), "i.2");
        assert!(second.next.is_some());

        let wrapped = daap_station_page_from_ids(&ids, &library, 4);
        assert_eq!(wrapped.tracks[0].id.as_str(), "i.5");
        assert!(!wrapped.tracks.is_empty());
        assert!(wrapped.next.is_some());

        let single = vec![1];
        let single_library = daap_refs(&single);
        let one = daap_station_page_from_ids(&single, &single_library, 0);
        let two = daap_station_page_from_ids(&single, &single_library, 1);
        assert!(!two.tracks.is_empty());
        assert_ne!(one.next, two.next);

        let empty = daap_station_page_from_ids(&[], &[], 0);
        assert!(empty.tracks.is_empty());
        assert!(empty.next.is_none());
    }

    #[test]
    fn daap_single_track_refresh_keeps_an_absolute_cursor() {
        let ids = vec![1];
        let library = daap_refs(&ids);
        let mut entry = DaapStationCacheEntry::new(ids.clone(), 0);
        assert!(entry.accepts(0));
        assert!(entry.accepts(9));
        assert!(!entry.accepts(10));

        let first = daap_station_page_from_ids(&entry.ids, &library, 0);
        assert_eq!(first.next.as_deref(), Some("1"));
        let second = daap_station_page_from_ids(&entry.ids, &library, 1);
        assert_eq!(second.next.as_deref(), Some("2"));

        // Il branch di refresh usato dal metodo pubblico conserva il cursore.
        let cursor = daap_station_refresh_cursor(false, true, 10);
        assert_eq!(cursor, 10);
        assert_eq!(daap_station_refresh_cursor(false, false, 10), 0);
        assert_eq!(daap_station_refresh_cursor(true, true, 10), 0);
        entry = DaapStationCacheEntry::new(entry.ids, cursor);
        assert!(entry.accepts(cursor));
        assert!(!entry.accepts(20));
        let after_refresh = daap_station_page_from_ids(&entry.ids, &library, cursor as usize);
        assert_eq!(after_refresh.next.as_deref(), Some("11"));
    }

    #[test]
    fn daap_station_skips_windows_without_library_matches() {
        let ids: Vec<u32> = (1..=15).collect();
        let library = daap_refs(&[15]);
        let page = daap_station_page_from_ids(&ids, &library, 0);
        assert_eq!(page.tracks.len(), 1);
        assert_eq!(page.tracks[0].id.as_str(), "i.15");
        assert_eq!(page.next.as_deref(), Some("20"));

        let no_matches = daap_station_page_from_ids(&ids, &daap_refs(&[999]), 0);
        assert!(no_matches.tracks.is_empty());
        assert!(no_matches.next.is_none());
    }

    #[test]
    fn local_id_helpers() {
        assert!(is_local("local:12"));
        assert!(!is_local("1440857781"));
        assert_eq!(local_row("local:12"), Some(12));
        assert_eq!(local_row("12"), None);
    }
}
