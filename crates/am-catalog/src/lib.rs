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

    /// Uploads the file of a local track straight into the account's cloud
    /// library (the Genius Fiber / UCGovernor flow of the official client,
    /// reversed in `re-am/findings-upload.md`) and waits until Apple's
    /// library answers for it, so the song can join playlists and reorder
    /// like every other track of the account.
    ///
    /// Returns the cloud twin of the track: a song with the library id
    /// (`i.…`) once Apple has it, or the untouched local one when the
    /// upload is queued but Apple has not listed the song yet.
    /// Cerca nella libreria cloud il gemello del brano locale (titolo e
    /// artista uguali, ignorando il caso): quando c'è, il brano è già
    /// su Apple e non va caricato di nuovo.
    async fn find_cloud_twin(
        apple: &std::sync::Arc<AppleClient>,
        title: &str,
        artist: &str,
    ) -> Option<Track> {
        let songs = apple.library_songs(100, 0).await.ok()?;
        songs
            .data
            .iter()
            .map(|song| song.to_track())
            .find(|candidate| {
                candidate.title.eq_ignore_ascii_case(title)
                    && candidate.artist.eq_ignore_ascii_case(artist)
            })
    }

    pub async fn upload_track_to_cloud(
        &self,
        track: &Track,
        data_dir: &std::path::Path,
    ) -> Result<Track, CatalogError> {
        let row_id = local_row(&track.id.0).ok_or_else(|| {
            CatalogError::NotFound("il brano non è un brano locale".into())
        })?;
        let row = self
            .db
            .list_local_tracks()
            .await?
            .into_iter()
            .find(|r| r.id == row_id)
            .ok_or_else(|| CatalogError::NotFound(format!("local:{row_id}")))?;
        let apple = self.apple().ok_or(CatalogError::NotConnected)?;
        // Già in libreria (upload precedenti): niente nuovo upload, si
        // aggiunge direttamente il gemello, come per un brano normale.
        if let Some(twin) = Self::find_cloud_twin(&apple, &row.title, &row.artist).await {
            tracing::info!(title = %row.title, "brano già in libreria cloud: niente nuovo upload");
            return Ok(twin);
        }
        let upload = am_cloudsync::upload::TrackUpload {
            persistent_id: track.id.0.clone(),
            title: row.title.clone(),
            artist: row.artist.clone(),
            album: row.album.clone(),
            duration_ms: row.duration_ms.unwrap_or(track.duration_ms.unwrap_or(0)),
            path: std::path::PathBuf::from(&row.path),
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
        // Apple impiega qualche secondo a rendere il brano visibile nella
        // libreria: cerca il gemello nella lista dei brani libreria.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(45);
        while std::time::Instant::now() < deadline {
            if let Some(twin) = Self::find_cloud_twin(&apple, &row.title, &row.artist).await {
                return Ok(twin);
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
        let body = apple.lyrics(song_id).await?;
        if let Some(ttml) = body.ttml {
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

    #[test]
    fn local_id_helpers() {
        assert!(is_local("local:12"));
        assert!(!is_local("1440857781"));
        assert_eq!(local_row("local:12"), Some(12));
        assert_eq!(local_row("12"), None);
    }
}
