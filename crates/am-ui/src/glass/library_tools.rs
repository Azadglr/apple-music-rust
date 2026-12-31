//! The search field and the genre chips of the library pages. What they show
//! is worked out when the library or a choice changes, never at every frame.
use super::GlassApp;
use crate::lang::tr;
use crate::theme::{colors, spacing};
use crate::{widgets, App};
use am_core::Track;
use rust_glass::accessibility::Role;
use rust_glass::prelude::*;
use std::collections::HashMap;
use std::sync::Arc;

const CHIP: f32 = 30.0;
/// Rows of chips shown before "More".
const ROWS: usize = 2;

/// The genre worth a chip: Apple puts "Music" on everything.
pub(crate) fn genre_of(track: &Track) -> Option<&str> {
    let genre = track.info.genre.as_deref()?.trim();
    (!genre.is_empty() && genre != "Music").then_some(genre)
}

/// Every genre of `tracks`, the ones with more songs first.
fn genres(tracks: &[Track]) -> Vec<String> {
    let mut count: HashMap<&str, usize> = HashMap::new();
    for genre in tracks.iter().filter_map(genre_of) {
        *count.entry(genre).or_default() += 1;
    }
    let mut genres: Vec<_> = count.into_iter().collect();
    genres.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    genres
        .into_iter()
        .map(|(name, _)| name.to_owned())
        .collect()
}

fn songs_shown(tracks: &[Track], genre: Option<&str>, query: &str) -> Vec<Track> {
    let found = crate::playlist_view::matching(tracks, query);
    match genre {
        None => found,
        Some(genre) => found
            .iter()
            .filter(|track| genre_of(track) == Some(genre))
            .cloned()
            .collect(),
    }
}

#[derive(Default)]
pub(crate) struct LibraryTools {
    songs_query: String,
    genre: Option<String>,
    all_genres: bool,
    /// The library the genres were read from.
    genres: Option<(u64, Arc<Vec<String>>)>,
    /// The library, search and genre of the rows kept.
    songs: Option<(u64, String, Option<String>, Arc<Vec<Track>>)>,
}

impl LibraryTools {
    fn genres(&mut self, revision: u64, tracks: &[Track]) -> Arc<Vec<String>> {
        match &self.genres {
            Some((of, list)) if *of == revision => list.clone(),
            _ => {
                let list = Arc::new(genres(tracks));
                // A genre whose last song left no longer narrows the page.
                if self.genre.as_ref().is_some_and(|g| !list.contains(g)) {
                    self.genre = None;
                }
                self.genres = Some((revision, list.clone()));
                list
            }
        }
    }

    /// The rows to show, or `None` for the whole library.
    fn songs(&mut self, revision: u64, tracks: &[Track]) -> Option<Arc<Vec<Track>>> {
        let query = self.songs_query.trim();
        if query.is_empty() && self.genre.is_none() {
            self.songs = None;
            return None;
        }
        match &self.songs {
            Some((of, asked, genre, rows))
                if *of == revision && asked == query && *genre == self.genre =>
            {
                Some(rows.clone())
            }
            _ => {
                let rows = Arc::new(songs_shown(tracks, self.genre.as_deref(), query));
                self.songs = Some((revision, query.to_owned(), self.genre.clone(), rows.clone()));
                Some(rows)
            }
        }
    }
}

/// A rounded search field as wide as the page, up to a readable width.
fn search_field(ui: &mut Ui, id: &str, query: &mut String, hint: &str) -> bool {
    let height = ui.ctx.theme.control_height;
    let width = ui.available_width();
    let area = ui.allocate(vec2(width, height));
    let area = rect(area.min.x, area.min.y, width.min(360.0), height);
    ui.row_in_rect(id, area, |ui| {
        let field = TextEdit::new(query).hint(hint).search();
        ui.add(field.width(area.width())).focused
    })
}

/// Chips in rows. Returns the chip pressed, by its place in `labels`.
fn chips(ui: &mut Ui, dark: bool, labels: &[(&str, bool)], rows: usize) -> Option<usize> {
    let width = ui.available_width();
    let mut places = Vec::new();
    let (mut x, mut row) = (0.0, 0);
    for (label, _) in labels {
        let layout = ui.layout_text(label, &TextStyle::new(13.0).weight(Weight::Medium));
        let chip = (layout.size.x + 26.0).min(width);
        if x > 0.0 && x + chip > width {
            x = 0.0;
            row += 1;
        }
        if row >= rows {
            break;
        }
        places.push((x, row, chip, layout));
        x += chip + spacing::SM;
    }
    let used = places.last().map_or(0, |(_, row, ..)| row + 1);
    let height = used as f32 * (CHIP + spacing::SM) - spacing::SM;
    let area = ui.allocate(vec2(width, height.max(0.0)));
    let mut pressed = None;
    for (index, (x, row, chip, layout)) in places.into_iter().enumerate() {
        let (label, on) = labels[index];
        let place = rect(
            area.min.x + x,
            area.min.y + row as f32 * (CHIP + spacing::SM),
            chip,
            CHIP,
        );
        let id = ui.make_id(("chip", label));
        let response = ui.interact(id, place, Sense::Click);
        ui.ctx.focusable(response.id);
        if let Some(node) = ui.access(response.id, Role::Button, place) {
            node.label(label).selected(on);
        }
        if response.hovered {
            ui.ctx.cursor = rust_glass::context::Cursor::Pointer;
        }
        let fill = if on {
            colors::SYSTEM_BLUE
        } else {
            colors::label(dark).alpha(if response.hovered { 0.13 } else { 0.07 })
        };
        ui.painter().fill(place, Corner::Capsule, fill);
        let ink = if on {
            colors::LABEL_ON_COLOR
        } else {
            colors::label(dark)
        };
        let at = place.center() - layout.size * 0.5;
        ui.painter().text(at, &layout, ink);
        ui.focus_ring(response.id, place, Corner::Capsule);
        if response.clicked {
            pressed = Some(index);
        }
    }
    pressed
}

/// How many of `labels` fit in the first rows, leaving room for "More".
fn overflow(ui: &mut Ui, labels: &[(&str, bool)], more: &str) -> Option<usize> {
    let width = ui.available_width();
    let chip = |ui: &mut Ui, label: &str| {
        let style = TextStyle::new(13.0).weight(Weight::Medium);
        (ui.layout_text(label, &style).size.x + 26.0).min(width)
    };
    let last = chip(ui, more);
    let (mut x, mut row, mut fits) = (0.0, 0, 0);
    for (index, (label, _)) in labels.iter().enumerate() {
        let size = chip(ui, label);
        if x > 0.0 && x + size > width {
            x = 0.0;
            row += 1;
        }
        if row >= ROWS {
            return Some(fits);
        }
        x += size + spacing::SM;
        // A chip followed by "More" on the last row.
        if row + 1 < ROWS || x + last <= width {
            fits = index + 1;
        }
    }
    None
}

impl GlassApp {
    pub(super) fn song_list(&mut self, ui: &mut Ui, app: &App) {
        let tracks = &app.library.tracks;
        self.text_editing |= search_field(
            ui,
            "song-search",
            &mut self.library_tools.songs_query,
            tr("Search in Songs"),
        );
        ui.space(spacing::MD);
        self.genre_chips(ui, app);
        match self.library_tools.songs(app.library_revision, tracks) {
            None => self.draw_tracks(ui, tracks, usize::MAX, app),
            Some(rows) if rows.is_empty() => {
                widgets::empty_state(ui, tr("No Results"), "", app.dark);
            }
            Some(rows) => self.draw_tracks(ui, &rows, usize::MAX, app),
        }
    }

    fn genre_chips(&mut self, ui: &mut Ui, app: &App) {
        let genres = self
            .library_tools
            .genres(app.library_revision, &app.library.tracks);
        if genres.len() < 2 {
            return;
        }
        let chosen = self.library_tools.genre.as_deref();
        let mut labels = vec![(tr("All"), chosen.is_none())];
        // The chosen genre stays in sight when the others are folded.
        let first = chosen.filter(|_| !self.library_tools.all_genres);
        labels.extend(first.map(|genre| (genre, true)));
        labels.extend(
            genres
                .iter()
                .map(String::as_str)
                .filter(|genre| first != Some(*genre))
                .map(|genre| (genre, chosen == Some(genre))),
        );
        let fits = overflow(ui, &labels, tr("More"));
        let mut rows = usize::MAX;
        if let Some(fits) = fits {
            if self.library_tools.all_genres {
                labels.push((tr("Less"), false));
            } else {
                labels.truncate(fits);
                labels.push((tr("More"), false));
                rows = ROWS;
            }
        }
        let toggle = fits.map(|_| labels.len() - 1);
        if let Some(index) = chips(ui, app.dark, &labels, rows) {
            if Some(index) == toggle {
                self.library_tools.all_genres = !self.library_tools.all_genres;
            } else {
                let genre = (index > 0).then(|| labels[index].0.to_owned());
                // Pressing the chosen chip again shows everything.
                self.library_tools.genre = genre.filter(|g| Some(g.as_str()) != chosen);
            }
            ui.ctx.request_repaint();
        }
        ui.space(spacing::LG);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glass::preview_tests::{preview_app, save_preview, services, track};
    use crate::glass::AppTrait;
    use crate::Screen;
    use rust_glass::headless::Headless;

    fn song(index: usize, genre: &str) -> Track {
        let mut track = track(index);
        track.info.genre = Some(genre.into());
        track
    }

    #[test]
    fn genres_are_counted_and_music_is_left_out() {
        let tracks = [
            song(0, "Pop"),
            song(1, "Rock"),
            song(2, "Rock"),
            song(3, "Music"),
        ];
        assert_eq!(genres(&tracks), ["Rock", "Pop"]);
    }

    #[test]
    fn a_genre_and_a_search_narrow_together() {
        let tracks = [song(0, "Pop"), song(1, "Rock"), song(2, "Rock")];
        let shown = songs_shown(&tracks, Some("Rock"), &tracks[2].title);
        assert_eq!(shown, [tracks[2].clone()]);
    }

    #[test]
    fn the_rows_follow_the_library_and_the_genre_leaves_with_its_songs() {
        let mut tools = LibraryTools {
            genre: Some("Pop".into()),
            ..Default::default()
        };
        let tracks = [song(0, "Pop"), song(1, "Rock")];
        assert_eq!(tools.songs(1, &tracks).unwrap().len(), 1);
        tools.genres(2, &tracks[1..]);
        assert!(tools.songs(2, &tracks[1..]).is_none());
    }

    #[tokio::test]
    async fn songs_page_preview() {
        let mut app = preview_app(services().await);
        let mut host = Headless::new(1280, 800, 1.0).expect("preview renderer");
        app.setup(&mut host.ctx);
        {
            let mut state = app.app.lock();
            state.screen = Screen::Songs;
            let genres = [
                "Pop",
                "Rock",
                "Hip-Hop/Rap",
                "Alternative",
                "Electronic",
                "Dance",
                "R&B/Soul",
                "Jazz",
                "Classical",
                "Soundtrack",
                "Country",
                "Reggae",
                "Metal",
                "Indie Pop",
                "Latin",
                "K-Pop",
                "Folk",
                "Blues",
                "Ambient",
                "Singer/Songwriter",
                "World",
            ];
            state.library.tracks = (0..63).map(|i| song(i, genres[i % genres.len()])).collect();
            state.library_revision += 1;
        }
        host.settle(&mut app, 0.6);
        save_preview(&host, 1280, 800, "library-genres");
    }
}
