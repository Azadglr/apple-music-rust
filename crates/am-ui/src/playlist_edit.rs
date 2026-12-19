//! Adding and removing the tracks of a playlist from the menu of a track.

use am_core::Track;

use crate::collections::local_playlist_row;
use crate::{App, Message, Screen, Task};

#[derive(Debug, Clone)]
pub enum PlaylistEdit {
    /// Adds a track to a playlist of the Apple Music account.
    AddToAccount {
        playlist: String,
        track: Box<Track>,
    },
    /// `playlist` is the id of the open page, local (`db:`) or of the account.
    Remove {
        playlist: String,
        track: Box<Track>,
    },
    /// Moves the track at `from` where the one at `to` is, as a drag of a
    /// row does. A local playlist keeps the order in the database; an
    /// account playlist sends the whole order to Apple's servers, the way
    /// their web player does.
    Reorder {
        playlist: String,
        from: usize,
        to: usize,
    },
    Added(Result<String, String>),
    Reordered(Result<(), String>),
    /// The order of one of the account's playlists was saved on the servers.
    ReorderedOnAccount {
        playlist: String,
        result: Result<(), String>,
    },
    Removed {
        playlist: String,
        track_id: String,
        result: Result<String, String>,
    },
}

impl App {
    /// The open playlist, when the user can take `track` out of it.
    pub(crate) fn removable_from(&self, track: &Track) -> Option<&str> {
        let Screen::Playlist(id) = &self.screen else {
            return None;
        };
        let editable = local_playlist_row(id).is_some()
            || self
                .detail_playlist
                .as_ref()
                .is_some_and(|playlist| playlist.id.0 == *id && playlist.editable);
        let listed = self.detail_tracks.iter().any(|t| t.id == track.id);
        (editable && listed).then_some(id.as_str())
    }

    pub(crate) fn update_playlist_edit(&mut self, message: PlaylistEdit) -> Task<Message> {
        match message {
            PlaylistEdit::AddToAccount { playlist, track } => {
                let catalog = self.services.catalog.clone_refs();
                return Task::perform(
                    async move {
                        catalog
                            .add_track_to_apple_playlist(&playlist, &track)
                            .await
                            .map(|()| format!("Aggiunto alla playlist: {}", track.title))
                            .map_err(|e| e.to_string())
                    },
                    |result| Message::PlaylistEdit(PlaylistEdit::Added(result)),
                );
            }
            PlaylistEdit::Remove { playlist, track } => {
                let catalog = self.services.catalog.clone_refs();
                let id = playlist.clone();
                let track_id = track.id.0.clone();
                return Task::perform(
                    async move {
                        match local_playlist_row(&id) {
                            Some(row) => catalog
                                .db()
                                .remove_playlist_entity(row, &track.id.0)
                                .await
                                .map_err(|e| e.to_string()),
                            None => catalog
                                .remove_from_apple_playlist(&id, &track.id.0)
                                .await
                                .map_err(|e| e.to_string()),
                        }
                        .map(|()| format!("Rimosso dalla playlist: {}", track.title))
                    },
                    move |result| {
                        Message::PlaylistEdit(PlaylistEdit::Removed {
                            playlist,
                            track_id,
                            result,
                        })
                    },
                );
            }
            PlaylistEdit::Reorder { playlist, from, to } => {
                let local = local_playlist_row(&playlist);
                let editable = local.is_some()
                    || self
                        .detail_playlist
                        .as_ref()
                        .is_some_and(|p| p.id.0 == playlist && p.editable);
                if !editable {
                    return Task::none();
                }
                // The page shows the new order at once; where it is kept
                // depends on the playlist.
                if matches!(&self.screen, Screen::Playlist(id) if *id == playlist)
                    && from < self.detail_tracks.len()
                    && to < self.detail_tracks.len()
                    && from != to
                {
                    let track = self.detail_tracks.remove(from);
                    self.detail_tracks.insert(to, track);
                }
                if let Some(row) = local {
                    let db = self.services.catalog.db().clone();
                    return Task::perform(
                        async move {
                            db.move_playlist_item(row, from, to)
                                .await
                                .map(|_| ())
                                .map_err(|e| e.to_string())
                        },
                        |result| Message::PlaylistEdit(PlaylistEdit::Reordered(result)),
                    );
                }
                // An account playlist: the order is saved on Apple's servers.
                let catalog = self.services.catalog.clone_refs();
                let id = playlist.clone();
                return Task::perform(
                    async move {
                        catalog
                            .reorder_apple_playlist(&id, from, to)
                            .await
                            .map_err(|e| e.to_string())
                    },
                    move |result| {
                        Message::PlaylistEdit(PlaylistEdit::ReorderedOnAccount { playlist, result })
                    },
                );
            }
            PlaylistEdit::ReorderedOnAccount { playlist, result } => match result {
                Ok(()) => {}
                Err(error) => {
                    // Apple refused the move: the page goes back to the order
                    // the servers have.
                    self.error = Some(error);
                    return Task::done(Message::OpenPlaylist(playlist));
                }
            },
            PlaylistEdit::Added(Ok(status)) => self.status = Some(status),
            PlaylistEdit::Reordered(Ok(())) => {}
            PlaylistEdit::Reordered(Err(error)) => self.error = Some(error),
            PlaylistEdit::Removed {
                playlist,
                track_id,
                result: Ok(status),
            } => {
                self.status = Some(status);
                // Apple takes a while to show the change: update the page here.
                if matches!(&self.screen, Screen::Playlist(id) if *id == playlist) {
                    self.detail_tracks.retain(|t| t.id.0 != track_id);
                    self.detail_total = u32::try_from(self.detail_tracks.len()).ok();
                }
                if local_playlist_row(&playlist).is_some() {
                    return Task::done(Message::LoadCollections);
                }
            }
            PlaylistEdit::Added(Err(error))
            | PlaylistEdit::Removed {
                result: Err(error), ..
            } => self.error = Some(error),
        }
        Task::none()
    }
}
