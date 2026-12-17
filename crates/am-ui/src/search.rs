//! State of the search page: typing suggestions, category tiles and the
//! position of every paged shelf.

use std::collections::HashMap;

use am_applemusic::search::{Item, Suggestions};

use crate::{App, Message, Task};

#[derive(Debug, Clone)]
pub enum SearchMsg {
    Suggested(String, Result<Suggestions, String>),
    LoadCategories,
    Categories(Result<Vec<Item>, String>),
    OpenCategory(Box<Item>),
    CategoryLoaded(String, Result<Vec<Item>, String>),
    CloseCategory,
    /// First entry shown by the shelf of a section.
    Page(usize, usize),
}

#[derive(Debug, Default)]
pub struct SearchState {
    /// The term the results on screen belong to.
    pub submitted: String,
    /// Suggestions and the term they were asked for.
    pub suggestions: Option<(String, Suggestions)>,
    pub categories: Vec<Item>,
    /// The open category and its playlists, `None` while they load.
    pub category: Option<(Item, Option<Vec<Item>>)>,
    pub pages: HashMap<usize, usize>,
}

impl App {
    /// Called on every change of the search field.
    pub(crate) fn suggest(&mut self) -> Task<Message> {
        let term = self.search.trim().to_string();
        if term.is_empty() {
            // An emptied field goes back to the landing page.
            self.results = None;
            self.search_state.suggestions = None;
            self.search_state.submitted.clear();
            return Task::none();
        }
        let catalog = self.services.catalog.clone_refs();
        let asked = term.clone();
        Task::perform(
            async move {
                catalog
                    .search_suggestions(&asked)
                    .await
                    .map_err(|e| e.to_string())
            },
            move |result| Message::Search(SearchMsg::Suggested(term.clone(), result)),
        )
    }

    pub(crate) fn submit_search(&mut self, term: &str) {
        self.search_state.submitted = term.to_string();
        self.search_state.category = None;
        self.search_state.pages.clear();
    }

    pub(crate) fn update_search(&mut self, message: SearchMsg) -> Task<Message> {
        match message {
            SearchMsg::Suggested(term, result) => match result {
                // A slower answer for an older term is dropped.
                Ok(suggestions) if term == self.search.trim() => {
                    self.search_state.suggestions = Some((term, suggestions));
                }
                Ok(_) => {}
                Err(error) => tracing::debug!(%error, "suggerimenti non disponibili"),
            },
            SearchMsg::LoadCategories => {
                if !self.search_state.categories.is_empty() {
                    return Task::none();
                }
                let catalog = self.services.catalog.clone_refs();
                return Task::perform(
                    async move { catalog.search_categories().await.map_err(|e| e.to_string()) },
                    |result| Message::Search(SearchMsg::Categories(result)),
                );
            }
            SearchMsg::Categories(result) => match result {
                Ok(categories) => self.search_state.categories = categories,
                // Without an account the genre tiles stay.
                Err(error) => tracing::warn!(%error, "categorie di ricerca non disponibili"),
            },
            SearchMsg::OpenCategory(category) => {
                let id = category.id.clone();
                self.search_state.pages.clear();
                self.search_state.category = Some((*category, None));
                let catalog = self.services.catalog.clone_refs();
                let asked = id.clone();
                return Task::perform(
                    async move {
                        catalog
                            .category_playlists(&asked)
                            .await
                            .map_err(|e| e.to_string())
                    },
                    move |result| Message::Search(SearchMsg::CategoryLoaded(id.clone(), result)),
                );
            }
            SearchMsg::CategoryLoaded(id, result) => {
                let Some((category, playlists)) = &mut self.search_state.category else {
                    return Task::none();
                };
                if category.id != id {
                    return Task::none();
                }
                match result {
                    Ok(found) => *playlists = Some(found),
                    Err(error) => {
                        self.search_state.category = None;
                        self.error = Some(error);
                    }
                }
            }
            SearchMsg::CloseCategory => self.search_state.category = None,
            SearchMsg::Page(section, first) => {
                self.search_state.pages.insert(section, first);
            }
        }
        Task::none()
    }
}
