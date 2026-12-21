//! Favourites, listening history and local playlists.
//!
//! The database keeps only ids for these, so the metadata of every track that
//! enters one of them is stored next to it: an Apple track can then be listed
//! after a restart without asking the catalogue again.

use std::collections::HashMap;

use am_core::{Artwork, Track};
use am_db::Db;
use rust_glass::icon::Icon;

use crate::{App, Message, Screen, Task};

const KIND: &str = "track";
const PLAYLIST_PREFIX: &str = "db:";
/// Rows shown in the history page.
const HISTORY_LIMIT: u32 = 100;

/// What the collection pages show.
#[derive(Debug, Clone, Default)]
pub struct Collections {
    pub favourites: Vec<Track>,
    pub played: Vec<Track>,
    pub playlists: Vec<am_db::Playlist>,
    /// Cover of each local playlist: the first artwork among its tracks.
    pub covers: HashMap<i64, Artwork>,
}

/// The playlist id used by the interface for a local playlist row.
pub fn local_playlist_id(row: i64) -> String {
    format!("{PLAYLIST_PREFIX}{row}")
}

pub fn local_playlist_row(id: &str) -> Option<i64> {
    id.strip_prefix(PLAYLIST_PREFIX)?.parse().ok()
}

fn metadata_key(id: &str) -> String {
    format!("track_meta:{id}")
}

async fn remember(db: &Db, track: &Track) -> Result<(), String> {
    let json = serde_json::to_string(track).map_err(|e| e.to_string())?;
    db.set_kv(&metadata_key(&track.id.0), &json)
        .await
        .map_err(|e| e.to_string())
}

/// Tracks for `ids`, in order; ids without stored metadata are left out.
async fn resolve(db: &Db, ids: impl IntoIterator<Item = String>) -> Result<Vec<Track>, String> {
    let mut tracks = Vec::new();
    for id in ids {
        let stored = db
            .get_kv(&metadata_key(&id))
            .await
            .map_err(|e| e.to_string())?;
        if let Some(track) = stored.and_then(|json| serde_json::from_str(&json).ok()) {
            tracks.push(track);
        }
    }
    Ok(tracks)
}

async fn load(db: Db) -> Result<Box<Collections>, String> {
    let error = |e: am_db::DbError| e.to_string();
    let favourites = db.favourites(KIND).await.map_err(error)?;
    let played = db.recent_ids(KIND, HISTORY_LIMIT).await.map_err(error)?;
    let playlists = db.playlists().await.map_err(error)?;
    let mut covers = HashMap::new();
    for playlist in &playlists {
        let ids: Vec<String> = playlist.items.iter().map(|item| item.1.clone()).collect();
        if let Some(cover) = resolve(&db, ids)
            .await?
            .into_iter()
            .find_map(|track| track.artwork)
        {
            covers.insert(playlist.id, cover);
        }
    }
    Ok(Box::new(Collections {
        favourites: resolve(&db, favourites).await?,
        played: resolve(&db, played).await?,
        playlists,
        covers,
    }))
}

impl App {
    fn db(&self) -> Db {
        self.services.catalog.db().clone()
    }

    /// Adds a started track to the history.
    pub(crate) fn record_play(&self, track: &Track) -> Task<Message> {
        let db = self.db();
        let track = track.clone();
        Task::perform(
            async move {
                remember(&db, &track).await?;
                db.record_play(KIND, &track.id.0, 0, false)
                    .await
                    .map_err(|e| e.to_string())?;
                load(db).await
            },
            Message::CollectionsLoaded,
        )
    }

    pub(crate) fn open_local_playlist(&mut self, row: i64) -> Task<Message> {
        let id = local_playlist_id(row);
        let db = self.db();
        let playlist = self.local_playlists.iter().find(|p| p.id == row);
        self.detail_title = playlist.map_or_else(|| "Playlist".into(), |p| p.name.clone());
        let result_id = id.clone();
        let load = Task::perform(
            async move {
                let items = db.playlist_items(row).await.map_err(|e| e.to_string())?;
                let tracks = resolve(&db, items.into_iter().map(|(_, id)| id)).await?;
                let stored = db
                    .playlists()
                    .await
                    .map_err(|e| e.to_string())?
                    .into_iter()
                    .find(|p| p.id == row);
                let (name, description) = stored.map_or_else(
                    || ("Playlist".to_string(), None),
                    |p| (p.name, p.description),
                );
                Ok((
                    am_core::Playlist {
                        id: am_core::Id::new(local_playlist_id(row)),
                        name,
                        description,
                        artwork: tracks.first().and_then(|t: &Track| t.artwork.clone()),
                        track_count: u32::try_from(tracks.len()).ok(),
                        curator: None,
                        modified: None,
                        copyright: None,
                        editable: true,
                    },
                    tracks,
                    None,
                ))
            },
            move |result| Message::PlaylistLoaded {
                id: result_id,
                result,
            },
        );
        Task::batch([self.navigate(Screen::Playlist(id)), load])
    }

    pub(crate) fn update_collections(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::LoadCollections => {
                return Task::perform(load(self.db()), Message::CollectionsLoaded);
            }
            Message::CollectionsLoaded(Ok(collections)) => {
                let collections = *collections;
                self.local_favourites = collections.favourites;
                self.played = collections.played;
                self.local_playlists = collections.playlists;
                self.local_covers = collections.covers;
                self.rebuild_favourites();
                let artwork: Vec<_> = self
                    .favourites
                    .iter()
                    .chain(&self.played)
                    .filter_map(|track| track.artwork.clone())
                    .take(24)
                    .chain(self.local_covers.values().cloned())
                    .collect();
                if !artwork.is_empty() {
                    return Task::done(Message::PrefetchArtworks(artwork));
                }
            }
            Message::CollectionsLoaded(Err(error)) => {
                // Do not leave an optimistic heart behind when the database
                // or the Apple rating request failed.
                self.rebuild_favourites();
                self.status = None;
                self.error = Some(error);
            }
            Message::ToggleFavourite(track) => {
                let db = self.db();
                let catalog = self.services.catalog.clone_refs();
                let favourite = !self.favourite_ids.contains(&track.id.0);
                let apple_rating =
                    !am_catalog::is_local(&track.id.0) && !track.id.0.starts_with("i.");
                let status = if favourite {
                    format!("Aggiunto ai preferiti: {}", track.title)
                } else {
                    format!("Rimosso dai preferiti: {}", track.title)
                };
                self.status = Some(status.clone());
                self.notify(Icon::Heart, status);
                // Shown at once; the reload below confirms what was stored.
                if favourite {
                    self.favourite_ids.insert(track.id.0.clone());
                } else {
                    self.favourite_ids.remove(&track.id.0);
                }
                return Task::perform(
                    async move {
                        // Catalog songs use Apple's rating endpoint as well as
                        // the local metadata cache. Library-only custom songs
                        // have no catalog id and remain device-local favourites.
                        if apple_rating {
                            catalog
                                .set_apple_favourite(&track.id.0, favourite)
                                .await
                                .map_err(|e| e.to_string())?;
                        }
                        remember(&db, &track).await?;
                        db.set_favourite(KIND, &track.id.0, favourite)
                            .await
                            .map_err(|e| e.to_string())?;
                        load(db).await
                    },
                    Message::CollectionsLoaded,
                );
            }
            Message::OpenArtist(name) => {
                self.replace_detail(None);
                self.detail_tracks = self
                    .library
                    .tracks
                    .iter()
                    .filter(|track| track.artist == name)
                    .cloned()
                    .collect();
                self.detail_artwork = self
                    .detail_tracks
                    .iter()
                    .find_map(|track| track.artwork.clone());
                self.detail_title = name.clone();
                self.detail_loading = false;
                // The library list shows the local songs, not the catalog page.
                self.artists.remove_route(&name);
                return self.navigate(Screen::Artist(name));
            }
            Message::PlaylistNameChanged(name) => self.playlist_name = name,
            Message::CreatePlaylist => {
                let name = self.playlist_name.trim().to_string();
                if name.is_empty() {
                    return Task::none();
                }
                self.playlist_name.clear();
                let db = self.db();
                let catalog = self.services.catalog.clone_refs();
                return Task::perform(
                    async move {
                        let row = db
                            .create_playlist(&name, None)
                            .await
                            .map_err(|e| e.to_string())?;
                        // The local playlist is safe: creating it on Apple's
                        // servers too is reported apart, without undoing it.
                        let apple = catalog
                            .create_apple_playlist(&name)
                            .await
                            .map_err(|e| e.to_string());
                        // When the cloud playlist was created, link it to the
                        // local row so that deleting either side removes both.
                        if let Ok(id) = &apple {
                            if let Err(error) = db.set_playlist_apple_id(row, id).await {
                                tracing::warn!(%error, "non riesco a collegare la playlist locale al cloud");
                            }
                            // Link the cloud playlist to its catalog
                            // counterpart: without it the official Apple
                            // clients hide its pin on the other devices.
                            if let Err(error) = catalog.link_apple_playlist_catalog(id).await {
                                tracing::warn!(%error, "non riesco a collegare la playlist al catalog");
                            }
                        }
                        Ok((row, name, apple))
                    },
                    Message::PlaylistCreated,
                );
            }
            Message::PlaylistCreated(Ok((row, name, apple))) => {
                match apple {
                    Ok(id) => {
                        tracing::info!(playlist = %name, id = %id, "playlist creata sul cloud");
                        let status = format!("Playlist «{name}» anche sul cloud");
                        self.status = Some(status.clone());
                        self.notify(Icon::Check, status);
                    }
                    Err(error) => {
                        tracing::warn!(playlist = %name, %error, "creazione playlist sul cloud non riuscita");
                        self.error = Some(format!("Playlist locale creata, ma sul cloud: {error}"))
                    }
                }
                return Task::batch([
                    Task::done(Message::LoadCollections),
                    Task::done(Message::OpenPlaylist(local_playlist_id(row))),
                    Task::done(Message::LoadPlaylists),
                ]);
            }
            Message::PlaylistCreated(Err(error)) => self.error = Some(error),
            Message::AddToPlaylist {
                playlist,
                track,
                front,
            } => {
                let db = self.db();
                let status = format!("Aggiunto alla playlist: {}", track.title);
                self.status = Some(status.clone());
                self.notify(Icon::Check, status);
                return Task::perform(
                    async move {
                        remember(&db, &track).await?;
                        if front {
                            db.prepend_playlist_item(playlist, KIND, &track.id.0)
                                .await
                                .map_err(|e| e.to_string())?;
                        } else {
                            db.append_playlist_item(playlist, KIND, &track.id.0)
                                .await
                                .map_err(|e| e.to_string())?;
                        }
                        load(db).await
                    },
                    Message::CollectionsLoaded,
                );
            }
            Message::AddToPlaylistRandom { playlist, track } => {
                let db = self.db();
                let status = format!("Aggiunto alla playlist: {}", track.title);
                self.status = Some(status.clone());
                self.notify(Icon::Check, status);
                return Task::perform(
                    async move {
                        remember(&db, &track).await?;
                        db.append_playlist_item(playlist, KIND, &track.id.0)
                            .await
                            .map_err(|e| e.to_string())?;
                        // It went in last: move it to a random place.
                        let len = db
                            .playlist_items(playlist)
                            .await
                            .map_err(|e| e.to_string())?
                            .len();
                        let nanos = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map_or(0, |d| d.subsec_nanos() as usize);
                        let to = (nanos ^ (nanos >> 9)) % len.max(1);
                        if len > 1 && to != len - 1 {
                            db.move_playlist_item(playlist, len - 1, to)
                                .await
                                .map_err(|e| e.to_string())?;
                        }
                        load(db).await
                    },
                    Message::CollectionsLoaded,
                );
            }
            _ => {}
        }
        Task::none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: &str) -> Track {
        Track {
            id: am_core::Id::new(id),
            title: id.into(),
            artist: "a".into(),
            album: "b".into(),
            album_id: None,
            artist_id: None,
            artwork: None,
            duration_ms: Some(1),
            disc_number: None,
            track_number: None,
            qualities: Vec::new(),
            has_lyrics: false,
            is_favourite: false,
            info: Default::default(),
        }
    }

    #[tokio::test]
    async fn collections_survive_with_their_metadata() {
        let db = Db::open_memory().await.expect("db");
        for id in ["1", "2"] {
            remember(&db, &track(id)).await.expect("metadata");
        }
        db.set_favourite(KIND, "1", true).await.expect("favourite");
        db.record_play(KIND, "2", 0, false).await.expect("play");
        let row = db.create_playlist("Mix", None).await.expect("playlist");
        db.append_playlist_item(row, KIND, "2").await.expect("item");

        let loaded = load(db).await.expect("load");
        assert_eq!(loaded.favourites, vec![track("1")]);
        assert_eq!(loaded.played, vec![track("2")]);
        assert_eq!(loaded.playlists.len(), 1);
        assert_eq!(
            local_playlist_row(&local_playlist_id(loaded.playlists[0].id)),
            Some(row)
        );
        assert_eq!(local_playlist_row("pl.abc"), None);
    }
}
