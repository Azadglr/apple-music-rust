//! The immersive lyrics page: the cover art as a slowly moving backdrop, large
//! lines that follow the song and words that light up as they are sung.

use std::rc::Rc;
use std::time::Instant;

use am_applemusic::lyrics::{active_line, LyricLine, Syllable};

/// Typical delay between the engine's position and what is audible.
const OUTPUT_LATENCY_S: f64 = 0.08;
use rust_glass::paint::Feather;
use rust_glass::prelude::*;
use rust_glass::text::TextLayout;
use rust_glass::Painter;

use super::GlassApp;
use crate::chrome::TITLE_BAR;
use crate::theme::{rounded, Metrics, SIDEBAR_WIDTH};
use crate::widgets;
use crate::{App, Message};

/// Silences at least this long are shown as three dots.
pub(super) const INTERLUDE: f64 = 5.0;
/// How long a manual scroll holds before the page follows the song again.
const MANUAL_HOLD: f64 = 3.5;

/// State the lyrics page keeps between frames.
#[derive(Default)]
pub(super) struct LyricsView {
    /// Last position reported by the engine and when it was first seen.
    clock: Option<(u64, Instant)>,
    /// Scroll chosen with the wheel and when to let go of it.
    manual: Option<(f32, f64)>,
    scroll: f32,
    /// First line of the lyrics on screen, to start a new song at the top.
    song: String,
}

/// The cover shrunk, blurred and saturated, to be stretched behind the lyrics.
pub(super) fn backdrop(cover: &image::DynamicImage) -> image::RgbaImage {
    let small = cover.thumbnail_exact(64, 64).to_rgba8();
    let mut soft = image::imageops::blur(&small, 7.0);
    for pixel in soft.pixels_mut() {
        let [r, g, b, _] = pixel.0.map(f32::from);
        let grey = 0.299 * r + 0.587 * g + 0.114 * b;
        for (channel, value) in pixel.0.iter_mut().zip([r, g, b]) {
            *channel = (grey + (value - grey) * 1.45).clamp(0.0, 255.0) as u8;
        }
    }
    soft
}

/// Text, whether a space follows it, and when it is sung.
type Part = (String, bool, Option<(f64, f64)>);

/// A syllable placed inside its line.
struct Glyphs {
    layout: Rc<TextLayout>,
    at: Vec2,
    timing: Option<(f64, f64)>,
}

struct Block {
    words: Vec<Glyphs>,
    background: Vec<Glyphs>,
    height: f32,
}

/// Where each syllable of a line goes: greedy wrapping that never splits a word.
fn flow(
    ui: &mut Ui,
    parts: &[Part],
    size: f32,
    width: f32,
    right: bool,
    top: f32,
) -> (Vec<Glyphs>, f32) {
    let style = TextStyle::new(size).weight(Weight::Bold);
    let space = ui.layout_text("a a", &style).size.x - ui.layout_text("aa", &style).size.x;
    let row_height = size * 1.28;
    let mut placed: Vec<Glyphs> = Vec::new();
    let (mut x, mut y, mut row_start) = (0.0_f32, top, 0);
    let mut index = 0;
    while index < parts.len() {
        let mut word = Vec::new();
        let mut word_width = 0.0;
        while let Some((text, space_after, timing)) = parts.get(index) {
            index += 1;
            let layout = ui.layout_text(text, &style);
            word_width += layout.size.x;
            word.push((layout, *timing));
            if *space_after {
                break;
            }
        }
        if x > 0.0 && x + word_width > width {
            if right {
                align_right(&mut placed[row_start..], width);
            }
            (x, y, row_start) = (0.0, y + row_height, placed.len());
        }
        for (layout, timing) in word {
            let advance = layout.size.x;
            placed.push(Glyphs {
                layout,
                at: vec2(x, y),
                timing,
            });
            x += advance;
        }
        x += space;
    }
    if right {
        align_right(&mut placed[row_start..], width);
    }
    let height = if placed.is_empty() {
        0.0
    } else {
        y - top + row_height
    };
    (placed, height)
}

fn align_right(row: &mut [Glyphs], width: f32) {
    let Some(last) = row.last() else { return };
    let shift = width - (last.at.x + last.layout.size.x);
    for glyphs in row {
        glyphs.at.x += shift;
    }
}

fn timed_parts(syllables: &[Syllable]) -> Vec<Part> {
    syllables
        .iter()
        .map(|s| (s.text.clone(), s.space_after, Some((s.begin, s.end))))
        .collect()
}

fn block(ui: &mut Ui, line: &LyricLine, size: f32, width: f32) -> Block {
    let lead = if line.syllables.is_empty() {
        line.text
            .split_whitespace()
            .map(|word| (word.to_string(), true, None))
            .collect()
    } else {
        timed_parts(&line.syllables)
    };
    let (words, height) = flow(ui, &lead, size, width, line.opposite, 0.0);
    let (background, extra) = flow(
        ui,
        &timed_parts(&line.background),
        size * 0.62,
        width,
        line.opposite,
        height + size * 0.08,
    );
    let extra = if extra > 0.0 {
        extra + size * 0.08
    } else {
        0.0
    };
    Block {
        words,
        background,
        height: height + extra,
    }
}

/// The silence before line `index`, if it is long enough to be shown.
fn interlude(lines: &[LyricLine], index: usize) -> Option<(f64, f64)> {
    let to = lines.get(index)?.begin;
    let from = match index.checked_sub(1) {
        Some(previous) => lines[previous].end?,
        None => 0.0,
    };
    (to - from >= INTERLUDE).then_some((from, to))
}

/// How much of a syllable has been sung, from 0 to 1.
fn progress((begin, end): (f64, f64), position: f64) -> f32 {
    ((position - begin) / (end - begin).max(0.05)).clamp(0.0, 1.0) as f32
}

/// Faint copies around a text: a glow under a lit word, a cheap defocus elsewhere.
fn halo(
    painter: &mut Painter<'_>,
    at: Vec2,
    layout: &Rc<TextLayout>,
    alpha: f32,
    radius: f32,
    scale: f32,
    origin: Vec2,
) {
    for offset in [
        vec2(1.0, 0.0),
        vec2(-1.0, 0.0),
        vec2(0.0, 1.0),
        vec2(0.0, -1.0),
        vec2(0.7, 0.7),
        vec2(-0.7, -0.7),
    ] {
        painter.text_scaled(
            at + offset * radius,
            layout,
            Color::white(alpha),
            scale,
            origin + offset * radius,
        );
    }
}

/// How one line looks this frame.
struct Look {
    /// 0 for a waiting line, 1 for the line being sung.
    emphasis: f32,
    /// Opacity of a line that is not being sung.
    resting: f32,
    blur: f32,
    size: f32,
    position: f64,
    origin: Vec2,
    mask: u32,
}

fn draw_words(painter: &mut Painter<'_>, words: &[Glyphs], base: Vec2, strength: f32, look: &Look) {
    let Look {
        emphasis,
        resting,
        blur,
        size,
        position,
        origin,
        mask,
    } = *look;
    let scale = 0.955 + 0.045 * emphasis;
    for word in words {
        let at = base + word.at;
        let Some(timing) = word.timing.filter(|_| emphasis > 0.01) else {
            let alpha = (resting + (1.0 - resting) * emphasis) * strength;
            if blur > 0.3 {
                halo(painter, at, &word.layout, alpha * 0.27, blur, scale, origin);
            } else {
                painter.text_scaled(at, &word.layout, Color::white(alpha), scale, origin);
            }
            continue;
        };
        let sung = progress(timing, position);
        let waiting = (resting + (0.4 - resting) * emphasis) * strength;
        let at = at + vec2(0.0, -size * 0.05 * sung * emphasis);
        painter.text_scaled(at, &word.layout, Color::white(waiting), scale, origin);
        if sung <= 0.0 {
            continue;
        }
        let bright = (resting + (1.0 - resting) * emphasis) * strength.max(0.86);
        if sung >= 1.0 {
            painter.text_scaled(at, &word.layout, Color::white(bright), scale, origin);
            continue;
        }
        // The lit part sweeps across the word with a soft edge.
        let soft = size * 0.45;
        let edge = (word.layout.size.x + soft) * sung;
        let from = origin + (at - origin) * scale;
        let lit = rect(
            from.x - size,
            from.y - size,
            size + edge * scale,
            word.layout.size.y * scale + size * 2.0,
        );
        // Masks combine with the one in force, so the page fade still applies.
        painter.with_mask(mask, |painter| {
            let sweep = painter.add_mask(
                lit,
                Corner::Radius(0.0),
                false,
                Feather {
                    left: 0.0,
                    top: 0.0,
                    right: soft,
                    bottom: 0.0,
                },
            );
            painter.with_mask(sweep, |painter| {
                halo(painter, at, &word.layout, 0.05, 2.5, scale, origin);
                painter.text_scaled(at, &word.layout, Color::white(bright), scale, origin);
            });
        });
    }
}

impl GlassApp {
    pub(super) fn draw_lyrics(&mut self, ctx: &mut Context, app: &App, metrics: Metrics) {
        let left = if metrics.sidebar {
            SIDEBAR_WIDTH + 1.0
        } else {
            0.0
        };
        let area = rect(left, 0.0, ctx.screen.width() - left, ctx.screen.height());
        region(ctx, "lyrics-page", area, |ui| {
            self.lyrics_backdrop(ui, app, area);
            let top = TITLE_BAR + if metrics.sidebar { 0.0 } else { 24.0 };
            let height = (metrics.player_y - 8.0 - top).max(0.0);
            let column = if area.width() >= 820.0 {
                (area.width() * 0.36).clamp(280.0, 440.0)
            } else {
                0.0
            };
            if column > 0.0 {
                self.lyrics_cover(ui, app, rect(area.min.x, top, column, height));
            }
            let view = rect(area.min.x + column, top, area.width() - column, height);
            self.lyrics_lines(ui, app, view);
        });
    }

    fn lyrics_backdrop(&self, ui: &mut Ui, app: &App, area: Rect) {
        let image = app
            .now
            .as_ref()
            .and_then(|track| track.artwork.as_ref())
            .and_then(|artwork| self.cover(artwork))
            .and_then(|cover| cover.backdrop);
        let moving = !ui.ctx.theme.reduce_motion;
        let time = if moving { ui.ctx.time as f32 } else { 0.0 };
        if image.is_some() && moving {
            ui.ctx
                .request_repaint_after(std::time::Duration::from_millis(33));
        }
        let aspect = area.width() / area.height().max(1.0);
        let mut painter = ui.painter();
        painter.fill(area, Corner::Radius(0.0), Color::hex(0x221628));
        if let Some(image) = image {
            // Two windows onto the blurred cover drifting against each other.
            for (layer, (speed, alpha)) in [(0.11, 1.0), (-0.07, 0.5)].into_iter().enumerate() {
                let phase = time * speed + layer as f32 * 2.4;
                let width = 0.56 + 0.06 * (phase * 0.7).sin();
                let size = vec2(width, width / aspect.max(1.0));
                let centre = vec2(0.5 + 0.18 * phase.cos(), 0.5 + 0.18 * (phase * 1.3).sin());
                let mut uv = rect(
                    centre.x - size.x * 0.5,
                    centre.y - size.y * 0.5,
                    size.x,
                    size.y,
                );
                if layer == 1 {
                    std::mem::swap(&mut uv.min.x, &mut uv.max.x);
                }
                painter.image(area, Corner::Radius(0.0), image, uv, Color::white(alpha));
            }
        }
        painter.gradient(
            area,
            Corner::Radius(0.0),
            Color::black(0.34),
            Color::black(0.62),
            vec2(0.0, 1.0),
        );
    }

    fn lyrics_cover(&self, ui: &mut Ui, app: &App, space: Rect) {
        let Some(track) = app.now.as_ref() else {
            return;
        };
        let size = (space.width() - 72.0)
            .min(space.height() - 110.0)
            .max(120.0);
        let cover = rect(
            space.center().x - size * 0.5,
            space.center().y - (size + 66.0) * 0.5,
            size,
            size,
        );
        ui.painter().shadow(
            cover,
            Corner::Radius(rounded::TILE),
            28.0,
            Color::black(0.45),
        );
        widgets::cover(
            ui,
            cover,
            self.artwork(track.artwork.as_ref()),
            rounded::TILE,
            true,
        );
        for (text, points, weight, color, offset) in [
            (&track.title, 20.0, Weight::Bold, Color::WHITE, 20.0),
            (
                &track.artist,
                16.0,
                Weight::Regular,
                Color::white(0.66),
                48.0,
            ),
        ] {
            let fitted = widgets::fitted(text, size, points);
            let layout = ui.layout_text(&fitted, &TextStyle::new(points).weight(weight));
            ui.painter().text(
                vec2(cover.center().x - layout.size.x * 0.5, cover.max.y + offset),
                &layout,
                color,
            );
        }
    }

    /// The song position, carried forward between the engine's reports.
    pub(super) fn lyrics_position(&mut self, app: &App) -> f64 {
        let reported = app.position_ms();
        let playing = app.transport == am_audio::Transport::Playing;
        let seen = match self.lyrics_view.clock {
            Some((position, seen)) if position == reported && playing => seen,
            _ => Instant::now(),
        };
        self.lyrics_view.clock = Some((reported, seen));
        // The engine counts frames handed to the device; the sound leaves the
        // speakers a buffer later. Without this the words run ahead of the voice.
        (reported as f64 / 1000.0 + seen.elapsed().as_secs_f64().min(1.0) - OUTPUT_LATENCY_S)
            .max(0.0)
    }

    fn lyrics_lines(&mut self, ui: &mut Ui, app: &App, view: Rect) {
        let lines = app.lyrics();
        if lines.is_empty() {
            let message = app
                .error
                .as_deref()
                .unwrap_or("Testo non disponibile per questo brano");
            let message = widgets::fitted(message, view.width() - 48.0, 20.0);
            let layout = ui.layout_text(&message, &TextStyle::new(20.0).weight(Weight::Semibold));
            ui.painter().text(
                view.center() - layout.size * 0.5,
                &layout,
                Color::white(0.7),
            );
            return;
        }

        if app.transport == am_audio::Transport::Playing {
            // 60 frames a second are enough for the sweep over the words, also
            // on faster screens. Springs still run at the screen's own rate.
            ui.ctx
                .request_repaint_after(std::time::Duration::from_millis(16));
        }
        let position = self.lyrics_position(app);
        // Plain lyrics carry no times: they are read and scrolled by hand.
        let plain = lines.iter().all(|line| line.begin == 0.0);
        let current = active_line(lines, position).filter(|_| !plain);
        if self.lyrics_view.song != lines[0].text {
            self.lyrics_view.song.clone_from(&lines[0].text);
            self.lyrics_view.manual = None;
            self.lyrics_view.scroll = 0.0;
        }

        let pad = (view.width() * 0.06).clamp(20.0, 56.0);
        let width = (view.width() - pad * 2.0).min(780.0);
        let left = view.min.x + pad;
        let size = (width / 17.0).clamp(24.0, 42.0).round();
        let gap = size * 0.85;

        // Lay the whole song out to know where each line sits.
        let mut blocks = Vec::with_capacity(lines.len());
        let mut tops = Vec::with_capacity(lines.len());
        let mut dots = None;
        let mut y = 0.0;
        for (index, line) in lines.iter().enumerate() {
            if let Some((from, to)) = interlude(lines, index) {
                let inside = position >= from && position < to - 0.3;
                let id = ui.make_id(("lyric-gap", index));
                let open = ui.ctx.animate_bool(id, inside, Tuning::SMOOTH);
                if open > 0.01 {
                    if inside {
                        dots = Some((y, open, ((position - from) / (to - from)) as f32));
                    }
                    y += (size + gap) * open;
                }
            }
            let laid = block(ui, line, size, width);
            tops.push(y);
            y += laid.height + gap;
            blocks.push(laid);
        }

        let anchor = view.height() * 0.36;
        let follow = match (dots, current) {
            (Some((top, ..)), _) => top + size * 0.5 - anchor,
            (None, Some(index)) => tops[index] + blocks[index].height * 0.5 - anchor,
            (None, None) => -view.height() * 0.08,
        };
        let now = ui.ctx.time;
        let wheel_id = ui.make_id("lyrics-wheel");
        let wheel = ui.scroll_wheel(wheel_id, view, false, true).y;
        if wheel != 0.0 {
            let from = self
                .lyrics_view
                .manual
                .map_or(self.lyrics_view.scroll, |manual| manual.0);
            let to = (from - wheel).clamp(-anchor, (y - anchor).max(0.0));
            let until = if plain {
                f64::INFINITY
            } else {
                now + MANUAL_HOLD
            };
            self.lyrics_view.manual = Some((to, until));
        }
        if self.lyrics_view.manual.is_some_and(|manual| manual.1 < now) {
            self.lyrics_view.manual = None;
        }
        let manual = self.lyrics_view.manual;
        let tuning = if manual.is_some() {
            Tuning::SNAP
        } else {
            Tuning::new(0.62, 0.92)
        };
        let scroll_id = ui.make_id(("lyrics-scroll", &self.lyrics_view.song));
        let scroll = ui
            .ctx
            .animate(scroll_id, manual.map_or(follow, |m| m.0), tuning);
        self.lyrics_view.scroll = scroll;
        if manual.is_some() {
            ui.ctx
                .request_repaint_after(std::time::Duration::from_millis(100));
        }

        // Lines fade out towards the top and above the player.
        let mask = ui.painter().add_mask(
            view,
            Corner::Radius(0.0),
            false,
            Feather {
                left: 0.0,
                top: view.height() * 0.14,
                right: 0.0,
                bottom: view.height() * 0.22,
            },
        );

        if let Some((top, open, sung)) = dots {
            let y = view.min.y + top - scroll + size * 0.5;
            let breathe = 1.0 + 0.12 * (ui.ctx.time as f32 * 2.6).sin();
            let mut painter = ui.painter();
            painter.with_mask(mask, |painter| {
                for dot in 0..3 {
                    let lit = (sung * 3.0 - dot as f32).clamp(0.0, 1.0);
                    let radius = size * 0.17 * open * breathe;
                    let centre = vec2(left + size * 0.2 + dot as f32 * size * 0.62, y);
                    painter.fill(
                        rect(
                            centre.x - radius,
                            centre.y - radius,
                            radius * 2.0,
                            radius * 2.0,
                        ),
                        Corner::Radius(radius),
                        Color::white((0.25 + 0.75 * lit) * open),
                    );
                }
            });
        }

        for (index, (line, laid)) in lines.iter().zip(&blocks).enumerate() {
            let top = view.min.y + tops[index] - scroll;
            if top > view.max.y || top + laid.height < view.min.y {
                continue;
            }
            // A line stays lit while it is still sung under the next one, and
            // goes out when an interlude starts.
            let overlapping =
                current.is_some_and(|c| index < c) && line.end.is_some_and(|end| position < end);
            let active = (current == Some(index) && dots.is_none()) || overlapping;
            let bounds = rect(left - 10.0, top - 8.0, width + 20.0, laid.height + 16.0);
            let id = ui.make_id(("lyric-line", index));
            let response = ui.interact(id, bounds.intersect(view), Sense::Click);
            ui.ctx.focusable(response.id);
            ui.ctx.access_label(response.id, &line.text);
            ui.focus_ring(response.id, bounds, Corner::Radius(12.0));
            if response.clicked() && !plain {
                self.lyrics_view.manual = None;
                self.send(Message::Seek(line.begin as f32 * 1000.0));
            }

            let emphasis = ui
                .ctx
                .animate_bool(id.with("on"), active, Tuning::new(0.45, 0.82));
            let distance = current.map_or(index + 1, |c| c.abs_diff(index)).min(5) as f32;
            let resting = if plain {
                0.82
            } else if response.hovered {
                0.78
            } else if manual.is_some() {
                0.55
            } else {
                (0.46 - 0.06 * distance).max(0.18)
            };
            let blur = if plain || manual.is_some() || response.hovered {
                0.0
            } else {
                (distance - 1.0).max(0.0) * 0.7 * (1.0 - emphasis)
            };
            let look = Look {
                emphasis,
                resting,
                blur,
                size,
                position,
                origin: vec2(
                    if line.opposite { left + width } else { left },
                    top + laid.height * 0.5,
                ),
                mask,
            };
            let base = vec2(left, top);
            let mut painter = ui.painter();
            painter.with_mask(mask, |painter| {
                draw_words(painter, &laid.words, base, 1.0, &look);
                draw_words(painter, &laid.background, base, 0.72, &look);
            });
        }
    }
}
