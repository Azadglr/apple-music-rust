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
    Added(Result<String, String>),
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
                            .add_to_apple_playlist(&playlist, &track.id.0)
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
            PlaylistEdit::Added(Ok(status)) => self.status = Some(status),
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
