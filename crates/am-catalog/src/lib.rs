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

use std::sync::Arc;

use am_applemusic::search::{Item, Kind, Section, Suggestions};
use am_applemusic::AppleClient;
use am_core::{Album, Id, QualityTier, Track};
use am_db::{Db, DbError, LocalTrack};
use parking_lot::RwLock;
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

/// Catalog service.
#[derive(Clone)]
pub struct Catalog {
    db: Db,
    apple: Arc<RwLock<Option<Arc<AppleClient>>>>,
}

impl Catalog {
    pub fn new(db: Db, apple: Option<Arc<AppleClient>>) -> Self {
        Self {
            db,
            apple: Arc::new(RwLock::new(apple)),
        }
    }

    /// Builds a catalog over a shared client slot, so connecting later is visible here.
    pub fn with_shared(db: Db, apple: Arc<RwLock<Option<Arc<AppleClient>>>>) -> Self {
        Self { db, apple }
    }

    /// Home as Apple Music builds it for this account, with the charts.
    pub async fn apple_home(&self) -> Result<Vec<am_applemusic::home::HomeSection>, CatalogError> {
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        Ok(apple.home().await?)
    }

    /// The editorial "Browse" page of the storefront.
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

    /// The underlying database.
    pub fn db(&self) -> &Db {
        &self.db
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
    ) -> Result<Option<(Track, String)>, CatalogError> {
        let resources = self.apple_library_song_resources().await?;
        for resource in resources {
            let candidate = resource.to_track();
            if Self::cloud_twin_matches(&candidate, local) {
                return Ok(Some((candidate, resource.id.clone())));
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
            .map(|(track, _)| track))
    }

    /// Rimuove un brano custom dalla libreria locale e, se presente, dal gemello
    /// nella libreria cloud. Il file audio locale non viene cancellato.
    /// La DELETE cloud viene fatta prima: se fallisce, la riga locale resta
    /// e il prossimo sync non la fa sembrare eliminata.
    pub async fn remove_track_from_library(&self, track: &Track) -> Result<(), CatalogError> {
        let row = local_row(&track.id.0);
        let mut cloud_id = track.id.0.starts_with("i.").then(|| track.id.0.clone());

        if row.is_some() && cloud_id.is_none() && self.has_apple() {
            if let Some((_, id)) = self.find_cloud_twin_resource(track).await? {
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
    pub async fn create_apple_playlist(&self, name: &str) -> Result<String, CatalogError> {
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        Ok(apple.create_playlist(name).await?)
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
    /// no favourites listing endpoint: ratings are requested in batches and a
    /// rating of `1` is the favourite state. Library-only songs without a
    /// catalog id cannot be rated through this endpoint and are skipped.
    pub async fn apple_favourites_from_library(
        &self,
        library: &[Track],
    ) -> Result<Vec<Track>, CatalogError> {
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        let mut favourites: Vec<Track> = Vec::new();
        for batch in library.chunks(50) {
            let ids: Vec<String> = batch
                .iter()
                .filter(|track| !track.id.0.starts_with("i."))
                .map(|track| track.id.0.clone())
                .collect();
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

    /// Changes the Apple rating of a catalog song.
    pub async fn set_apple_favourite(&self, id: &str, favourite: bool) -> Result<(), CatalogError> {
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        Ok(apple.set_favourite(id, favourite).await?)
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
            let (mut socket, _) = listener.accept().await.expect("connection");
            let mut buffer = [0u8; 4096];
            let read = socket.read(&mut buffer).await.expect("request");
            let request = String::from_utf8_lossy(&buffer[..read]).into_owned();
            let body = r#"{"data":[
                {"id":"101","attributes":{"rating":1}},
                {"id":"102","attributes":{"rating":-1}}
            ]}"#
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
            request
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
        assert_eq!(favourites.len(), 1);
        assert_eq!(favourites[0].id.0, "101");
        let request = server.await.expect("server task");
        assert!(request.starts_with("GET /v1/me/ratings/songs?"));
        assert!(request.contains("101"));
        assert!(request.contains("102"));
        assert!(!request.contains("i.custom"));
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

    #[test]
    fn local_id_helpers() {
        assert!(is_local("local:12"));
        assert!(!is_local("1440857781"));
        assert_eq!(local_row("local:12"), Some(12));
        assert_eq!(local_row("12"), None);
    }
}
