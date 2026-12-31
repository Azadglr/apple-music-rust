//! Making playlist folders and moving playlists in them. They are changed on Apple's
//! servers, so every device of the account gets them.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use am_core::PlaylistFolder;
use rust_glass::icon::Icon;

use crate::lang::{fill, tr};
use crate::{App, Folders, Message, Task};

/// Apple's list may lag behind a change this long. After that it is right.
const LAG: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, Clone)]
pub enum FolderMessage {
    Create {
        name: String,
        parent: Option<String>,
        /// A playlist to put in it.
        playlist: Option<String>,
    },
    Created {
        account: usize,
        name: String,
        parent: Option<String>,
        playlist: Option<String>,
        result: Result<String, String>,
    },
    /// Without a folder the playlist goes out of the one it is in.
    Move {
        playlist: String,
        folder: Option<String>,
    },
    Moved {
        account: usize,
        playlist: String,
        result: Result<(), String>,
    },
}

/// What was changed here and Apple may not list yet.
#[derive(Default)]
pub(crate) struct FolderEdits {
    made: Vec<(PlaylistFolder, Instant)>,
    /// Where each playlist was put, and where it was before.
    moved: HashMap<String, Move>,
    creating: bool,
    moving: HashSet<String>,
}

struct Move {
    to: Option<String>,
    from: Option<String>,
    at: Instant,
}

/// The folder a playlist is in.
fn home<'a>(folders: &'a [PlaylistFolder], playlist: &str) -> Option<&'a str> {
    let folder = folders
        .iter()
        .find(|folder| folder.playlists.iter().any(|id| id == playlist))?;
    Some(&folder.id)
}

fn put(folders: &mut [PlaylistFolder], playlist: &str, to: Option<&str>) {
    for folder in folders {
        folder.playlists.retain(|id| id != playlist);
        if Some(folder.id.as_str()) == to {
            folder.playlists.push(playlist.to_string());
        }
    }
}

/// Whether `parent` has a folder called `name`. Two would be shown as one.
pub(crate) fn taken(folders: &[PlaylistFolder], name: &str, parent: Option<&str>) -> bool {
    folders
        .iter()
        .any(|folder| folder.parent.as_deref() == parent && folder.name.trim() == name.trim())
}

impl FolderEdits {
    /// Adds to Apple's list what it does not have yet.
    fn complete(&mut self, mut folders: Folders, now: Instant) -> Folders {
        self.made.retain(|(folder, at)| {
            let listed = folders.iter().any(|known| known.id == folder.id)
                || taken(&folders, &folder.name, folder.parent.as_deref());
            let waiting = !listed && now.duration_since(*at) < LAG;
            if waiting {
                folders.push(folder.clone());
            }
            waiting
        });
        self.moved.retain(|playlist, change| {
            let to = change.to.as_deref();
            let exists = to.is_none_or(|to| folders.iter().any(|folder| folder.id == to));
            let waiting =
                exists && home(&folders, playlist) != to && now.duration_since(change.at) < LAG;
            if waiting {
                put(&mut folders, playlist, to);
            }
            waiting
        });
        folders
    }
}

impl App {
    pub(crate) fn show_playlist_folders(&mut self, folders: Folders) {
        self.playlist_folders = self.folder_edits.complete(folders, Instant::now());
    }

    pub(crate) fn folder_of(&self, playlist: &str) -> Option<&str> {
        home(&self.playlist_folders, playlist)
    }

    pub(crate) fn update_playlist_folders(&mut self, message: FolderMessage) -> Task<Message> {
        let account = self.account_mark();
        match message {
            FolderMessage::Create {
                name,
                parent,
                playlist,
            } => {
                let name = name.trim().to_string();
                if name.is_empty() || self.folder_edits.creating {
                    return Task::none();
                }
                if taken(&self.playlist_folders, &name, parent.as_deref()) {
                    self.error = Some(fill("There is already a folder “{0}” here.", &[&name]));
                    return Task::none();
                }
                self.folder_edits.creating = true;
                let catalog = self.services.catalog.clone_refs();
                let (sent, place) = (name.clone(), parent.clone());
                Task::perform(
                    async move {
                        catalog
                            .create_playlist_folder(&sent, place.as_deref())
                            .await
                            .map_err(|error| error.to_string())
                    },
                    move |result| {
                        Message::PlaylistFolder(FolderMessage::Created {
                            account,
                            name,
                            parent,
                            playlist,
                            result,
                        })
                    },
                )
            }
            FolderMessage::Created { account: other, .. }
            | FolderMessage::Moved { account: other, .. }
                if other != account =>
            {
                Task::none()
            }
            FolderMessage::Created {
                name,
                parent,
                playlist,
                result,
                ..
            } => {
                self.folder_edits.creating = false;
                let id = match result {
                    Ok(id) => id,
                    Err(error) => {
                        self.error = Some(fill("Folder not created: {0}", &[&error]));
                        return Task::none();
                    }
                };
                self.notify(
                    Icon::Check,
                    fill("Folder “{0}” created on all your devices", &[&name]),
                );
                let folder = PlaylistFolder {
                    id: id.clone(),
                    name,
                    parent,
                    playlists: Vec::new(),
                };
                self.folder_edits.made.push((folder, Instant::now()));
                let folders = std::mem::take(&mut self.playlist_folders);
                self.show_playlist_folders(folders);
                match playlist {
                    Some(playlist) => self.update_playlist_folders(FolderMessage::Move {
                        playlist,
                        folder: Some(id),
                    }),
                    None => Task::none(),
                }
            }
            FolderMessage::Move { playlist, folder } => {
                let from = self.folder_of(&playlist).map(str::to_string);
                if from == folder || !self.folder_edits.moving.insert(playlist.clone()) {
                    return Task::none();
                }
                put(&mut self.playlist_folders, &playlist, folder.as_deref());
                let change = Move {
                    to: folder.clone(),
                    from,
                    at: Instant::now(),
                };
                self.folder_edits.moved.insert(playlist.clone(), change);
                let catalog = self.services.catalog.clone_refs();
                let id = playlist.clone();
                Task::perform(
                    async move {
                        catalog
                            .move_playlist_to_folder(&id, folder.as_deref())
                            .await
                            .map_err(|error| error.to_string())
                    },
                    move |result| {
                        Message::PlaylistFolder(FolderMessage::Moved {
                            account,
                            playlist,
                            result,
                        })
                    },
                )
            }
            FolderMessage::Moved {
                playlist, result, ..
            } => {
                self.folder_edits.moving.remove(&playlist);
                match result {
                    Ok(()) => self.notify(Icon::Check, tr("Playlist moved on all your devices")),
                    Err(error) => {
                        if let Some(change) = self.folder_edits.moved.remove(&playlist) {
                            put(
                                &mut self.playlist_folders,
                                &playlist,
                                change.from.as_deref(),
                            );
                        }
                        self.error = Some(fill("Playlist not moved: {0}", &[&error]));
                    }
                }
                Task::none()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(id: &str, name: &str, playlists: &[&str]) -> PlaylistFolder {
        PlaylistFolder {
            id: id.into(),
            name: name.into(),
            parent: None,
            playlists: playlists.iter().map(|id| id.to_string()).collect(),
        }
    }

    #[tokio::test]
    async fn a_new_folder_and_a_moved_playlist_stay_while_apple_lags() {
        let services = crate::glass::preview_tests::services().await;
        let (mut app, _) = App::new(services.clone());
        let old = vec![folder("p.a", "A", &["p.1", "p.2"])];
        app.show_playlist_folders(old.clone());
        let account = app.account_mark();
        let created = |account| FolderMessage::Created {
            account,
            name: "Trip".into(),
            parent: None,
            playlist: Some("p.1".into()),
            result: Ok("p.trip".into()),
        };
        // The answer for another account is dropped.
        drop(app.update_playlist_folders(created(account + 1)));
        assert_eq!(app.playlist_folders, old);
        drop(app.update_playlist_folders(created(account)));
        let wanted = [
            folder("p.a", "A", &["p.2"]),
            folder("p.trip", "Trip", &["p.1"]),
        ];
        assert_eq!(app.playlist_folders, wanted);
        // Apple still answers with the old list.
        app.show_playlist_folders(old.clone());
        assert_eq!(app.playlist_folders, wanted);
        // Then it has both, and a later change from another device is followed.
        app.show_playlist_folders(wanted.to_vec());
        app.show_playlist_folders(old.clone());
        assert_eq!(app.playlist_folders, old);
        services.engine.shutdown();
    }

    #[tokio::test]
    async fn a_refused_move_goes_back_and_a_double_name_is_not_sent() {
        let services = crate::glass::preview_tests::services().await;
        let (mut app, _) = App::new(services.clone());
        let old = vec![folder("p.a", "A", &["p.1"]), folder("p.b", "B", &[])];
        app.show_playlist_folders(old.clone());
        drop(app.update_playlist_folders(FolderMessage::Move {
            playlist: "p.1".into(),
            folder: Some("p.b".into()),
        }));
        assert_eq!(app.folder_of("p.1"), Some("p.b"));
        let account = app.account_mark();
        drop(app.update_playlist_folders(FolderMessage::Moved {
            account,
            playlist: "p.1".into(),
            result: Err("no".into()),
        }));
        assert_eq!(app.playlist_folders, old);
        assert!(app.error.take().is_some());
        drop(app.update_playlist_folders(FolderMessage::Create {
            name: " A ".into(),
            parent: None,
            playlist: None,
        }));
        assert!(app.error.is_some() && !app.folder_edits.creating);
        services.engine.shutdown();
    }
}
