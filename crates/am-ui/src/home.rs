//! Loading the Home shelves and starting a station from one of them.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use am_applemusic::browse::BrowseBlock;
use am_applemusic::home::HomeSection;
use am_core::Track;

use crate::{App, Message, Task};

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
        let catalog = self.services.catalog.clone_refs();
        Task::perform(
            async move { catalog.apple_station(&id).await.map_err(|e| e.to_string()) },
            Message::StationLoaded,
        )
    }

    pub(crate) fn station_loaded(&mut self, result: Result<Vec<Track>, String>) -> Task<Message> {
        match result {
            Ok(tracks) if !tracks.is_empty() => {
                return Task::done(Message::PlayTracks { tracks, start: 0 });
            }
            Ok(_) => self.error = Some("La stazione non ha brani da riprodurre.".to_string()),
            Err(error) => self.error = Some(error),
        }
        Task::none()
    }
}
