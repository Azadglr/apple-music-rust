//! The covers held by the renderer. Each one takes memory for as long as it
//! lives, so only the most recently drawn are kept.

use std::cell::Cell;
use std::collections::HashMap;

use rust_glass::prelude::{Color, ImageId};

/// Covers kept beyond the ones on screen: enough to scroll back and forth
/// without downloading again.
pub(super) const CAPACITY: usize = 200;

pub(super) struct Cover {
    pub image: ImageId,
    /// The blurred copy drawn behind the lyrics.
    pub backdrop: Option<ImageId>,
    /// The color the interface takes while its song is in the player.
    pub color: Option<Color>,
    used: Cell<u64>,
}

#[derive(Default)]
pub(super) struct ArtworkCache {
    covers: HashMap<String, Cover>,
    frame: u64,
}

impl ArtworkCache {
    pub fn contains(&self, url: &str) -> bool {
        self.covers.contains_key(url)
    }

    pub fn insert(&mut self, url: String, image: ImageId, backdrop: Option<ImageId>) {
        let used = Cell::new(self.frame);
        let cover = Cover {
            image,
            backdrop,
            color: None,
            used,
        };
        self.covers.insert(url, cover);
    }

    pub fn set_color(&mut self, url: &str, color: Color) {
        if let Some(cover) = self.covers.get_mut(url) {
            cover.color = Some(color);
        }
    }

    /// The cover of `url`, marked as drawn in this frame.
    pub fn get(&self, url: &str) -> Option<&Cover> {
        let cover = self.covers.get(url)?;
        cover.used.set(self.frame);
        Some(cover)
    }

    /// The cover of `url` for something that may be scrolled out of sight, which
    /// therefore does not keep it alive.
    pub fn peek(&self, url: &str) -> Option<&Cover> {
        self.covers.get(url)
    }

    /// Starts a new frame and takes out the covers drawn longest ago until
    /// `capacity` are left. Those drawn in the last frame always stay.
    pub fn next_frame(&mut self, capacity: usize) -> Vec<(String, Cover)> {
        let drawn = self.frame;
        self.frame += 1;
        let excess = self.covers.len().saturating_sub(capacity);
        if excess == 0 {
            return Vec::new();
        }
        let mut old: Vec<(u64, String)> = self
            .covers
            .iter()
            .filter(|(_, cover)| cover.used.get() < drawn)
            .map(|(url, cover)| (cover.used.get(), url.clone()))
            .collect();
        old.sort();
        old.into_iter()
            .take(excess)
            .filter_map(|(_, url)| self.covers.remove_entry(&url))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filled(count: u32) -> ArtworkCache {
        let mut cache = ArtworkCache::default();
        for n in 0..count {
            cache.next_frame(usize::MAX);
            cache.insert(n.to_string(), ImageId(n), None);
        }
        cache
    }

    fn urls(evicted: &[(String, Cover)]) -> Vec<&str> {
        evicted.iter().map(|(url, _)| url.as_str()).collect()
    }

    #[test]
    fn the_cover_drawn_longest_ago_goes_first() {
        let mut cache = filled(4);
        cache.get("0");
        assert_eq!(urls(&cache.next_frame(2)), ["1", "2"]);
        assert!(cache.contains("0") && cache.contains("3"));
    }

    #[test]
    fn peeking_does_not_keep_a_cover() {
        let mut cache = filled(3);
        cache.peek("0");
        assert_eq!(urls(&cache.next_frame(2)), ["0"]);
    }

    #[test]
    fn covers_on_screen_stay_even_over_capacity() {
        let mut cache = filled(3);
        cache.next_frame(usize::MAX);
        for n in ["0", "1", "2"] {
            cache.get(n);
        }
        assert!(cache.next_frame(1).is_empty());
    }
}
