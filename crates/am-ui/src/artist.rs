//! Loading the page of a catalog artist.

use std::collections::HashMap;

use am_applemusic::artist::ArtistPage;

use crate::{App, Message, Screen, Task};

/// Pages kept so that "back" finds them without retaining an unbounded set.
const KEPT: usize = 8;

#[derive(Default)]
pub(crate) struct Artists {
    /// By name, which is what `Screen::Artist` carries.
    pub pages: HashMap<String, ArtistPage>,
    pub loading: Option<String>,
    /// First card shown, per artist and row.
    pub first: HashMap<(String, usize), usize>,
    /// Whose "i" panel is open.
    pub info: Option<String>,
    /// Least recently used first; the last entry is the current page.
    order: Vec<String>,
    /// Catalog ids remain available even after a page is evicted, so Back can
    /// reload it without keeping the page itself in memory.
    ids: HashMap<String, String>,
}

impl Artists {
    fn touch(&mut self, name: &str) {
        self.order.retain(|entry| entry != name);
        self.order.push(name.to_string());
    }

    pub(crate) fn remove_page(&mut self, name: &str) {
        self.pages.remove(name);
        self.order.retain(|entry| entry != name);
        self.first.retain(|(artist, _), _| artist != name);
    }

    pub(crate) fn remove_route(&mut self, name: &str) {
        self.remove_page(name);
        self.ids.remove(name);
    }

    fn make_room(&mut self) {
        if self.pages.len() < KEPT {
            return;
        }
        let oldest = self
            .order
            .first()
            .cloned()
            .or_else(|| self.pages.keys().next().cloned());
        if let Some(oldest) = oldest {
            self.remove_page(&oldest);
        }
    }
}

impl App {
    pub(crate) fn open_artist_route(&mut self, name: String) -> Task<Message> {
        match self.artists.ids.get(&name).cloned() {
            Some(id) => self.open_artist_page(id, name),
            None => self.update(Message::OpenArtist(name)),
        }
    }

    pub(crate) fn open_artist_page(&mut self, id: String, name: String) -> Task<Message> {
        self.error = None;
        self.artists.ids.insert(name.clone(), id.clone());
        let navigate = self.navigate(Screen::Artist(name.clone()));
        if self.artists.pages.contains_key(&name) {
            self.artists.touch(&name);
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
                if !self.artists.pages.contains_key(&name) {
                    self.artists.make_room();
                }
                self.artists.pages.insert(name.clone(), *page);
                self.artists.touch(&name);
            }
            Err(error) => self.error = Some(error),
        }
    }
}
