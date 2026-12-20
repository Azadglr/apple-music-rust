//! Animated covers of the cards and page headers on screen. Each one is a
//! decoder of its own, so only a few play at a time, and it stops as soon as it
//! is no longer drawn.

use std::collections::HashMap;

use rust_glass::prelude::*;

use super::motion::MotionPlayer;
use super::GlassApp;
use crate::{Message, MotionSlot};

/// Covers animating at once: the first ones drawn, from the top of the page.
const PLAYING: usize = 4;

#[derive(Default)]
pub(super) struct CardMotion {
    covers: HashMap<String, Cover>,
    frame: u64,
}

#[derive(Default)]
struct Cover {
    slot: MotionSlot,
    /// Empty when Apple has no animation for this one.
    video: Option<Vec<u8>>,
    player: Option<MotionPlayer>,
    image: Option<ImageId>,
    drawn: u64,
}

impl Drop for Cover {
    fn drop(&mut self) {
        self.slot.cancel();
    }
}

impl GlassApp {
    /// The current frame of the animated cover behind `key`, for a cover of
    /// `side` points that is on screen. `None` until there is one to show.
    pub(super) fn motion_cover(
        &mut self,
        ctx: &mut Context,
        key: &str,
        _side: f32,
    ) -> Option<ImageId> {
        if ctx.theme.reduce_motion {
            return None;
        }
        let frame = self.card_motion.frame;
        if !self.card_motion.covers.contains_key(key) {
            let playing = self.card_motion.covers.values();
            // Covers known to have no animation do not take a place.
            let playing = playing.filter(|cover| !matches!(&cover.video, Some(v) if v.is_empty()));
            if playing.count() >= PLAYING {
                return None;
            }
            let cover = Cover::default();
            // Keep one rendition per animation. The width is part of the
            // disk-cache key, so varying it downloads the same video again.
            let width = 480;
            self.send(Message::LoadCardMotion(
                key.to_string(),
                width,
                cover.slot.clone(),
            ));
            self.card_motion.covers.insert(key.to_string(), cover);
        }
        let cover = self.card_motion.covers.get_mut(key)?;
        // The same cover twice in a frame must not free the image already drawn.
        if cover.drawn == frame && cover.image.is_some() {
            return cover.image;
        }
        cover.drawn = frame;
        if cover.video.is_none() {
            cover.video = cover.slot.lock().take();
            if cover.video.is_none() {
                ctx.request_repaint_after(std::time::Duration::from_millis(200));
            }
        }
        if cover.player.is_none() {
            if let Some(video) = cover.video.as_ref().filter(|video| !video.is_empty()) {
                cover.player = Some(MotionPlayer::start(video.clone(), ctx.waker()));
            }
        }
        if let Some(next) = cover.player.as_ref().and_then(MotionPlayer::take_frame) {
            if let Some(old) = cover.image.take() {
                ctx.remove_image(old);
            }
            cover.image = Some(ctx.add_image(next.width, next.height, next.rgba));
        }
        cover.image
    }

    /// Stops the covers the last frame did not draw, then starts a new one.
    pub(super) fn sweep_card_motion(&mut self, ctx: &mut Context) {
        let drawn = self.card_motion.frame;
        self.card_motion.frame += 1;
        self.card_motion.covers.retain(|_, cover| {
            let keep = cover.drawn == drawn;
            if !keep {
                if let Some(image) = cover.image.take() {
                    ctx.remove_image(image);
                }
            }
            keep
        });
    }
}


impl CardMotion {
    /// Stops every decoder and releases every card texture while the window is
    /// hidden. The next visible frame asks for the covers again.
    pub(super) fn stop_all(&mut self, ctx: &mut Context) {
        for (_, mut cover) in self.covers.drain() {
            cover.slot.cancel();
            cover.player = None;
            if let Some(image) = cover.image.take() {
                ctx.remove_image(image);
            }
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stop_all_cancels_slots_and_releases_covers() {
        let mut ctx = Context::new();
        let slot = MotionSlot::default();
        let image = ctx.add_image(1, 1, vec![0; 4]);
        let cover = Cover {
            slot: slot.clone(),
            video: Some(Vec::new()),
            player: None,
            image: Some(image),
            drawn: 0,
        };
        let mut motion = CardMotion::default();
        motion.covers.insert("cover".into(), cover);
        motion.stop_all(&mut ctx);
        assert!(motion.covers.is_empty());
        assert!(slot.is_cancelled());
    }
}
