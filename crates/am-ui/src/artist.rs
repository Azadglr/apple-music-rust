//! Loading the page of a catalog artist.

use std::collections::HashMap;

use am_applemusic::artist::ArtistPage;

use crate::{App, Message, Screen, Task};

/// Pages kept so that "back" finds them.
const KEPT: usize = 16;

#[derive(Default)]
pub(crate) struct Artists {
    /// By name, which is what `Screen::Artist` carries.
    pub pages: HashMap<String, ArtistPage>,
    pub loading: Option<String>,
    /// First card shown, per artist and row.
    pub first: HashMap<(String, usize), usize>,
    /// Whose "i" panel is open.
    pub info: Option<String>,
}

impl App {
    pub(crate) fn open_artist_page(&mut self, id: String, name: String) -> Task<Message> {
        self.error = None;
        let navigate = self.navigate(Screen::Artist(name.clone()));
        if self.artists.pages.contains_key(&name) {
            return navigate;
        }
        self.artists.loading = Some(name.clone());
        let catalog = self.services.catalog.clone_refs();
        let load = Task::perform(
            async move {
                catalog
                    .apple_artist_page(&id)
                    .await
                    .map_err(|e| e.to_string())
            },
            move |result| Message::ArtistLoaded {
                name: name.clone(),
                result: result.map(Box::new),
            },
        );
        Task::batch([navigate, load])
    }

    pub(crate) fn artist_loaded(&mut self, name: String, result: Result<Box<ArtistPage>, String>) {
        if self.artists.loading.as_ref() == Some(&name) {
            self.artists.loading = None;
        }
        match result {
            Ok(page) => {
                if self.artists.pages.len() >= KEPT {
                    self.artists.pages.clear();
                    self.artists.first.clear();
                }
                self.artists.pages.insert(name, *page);
            }
            Err(error) => self.error = Some(error),
        }
    }
}
