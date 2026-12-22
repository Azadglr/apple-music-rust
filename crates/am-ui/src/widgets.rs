//! Small Liquid Glass widgets shared by the Apple Music screens.

use rust_glass::accessibility::Role;
use rust_glass::input::Key;
use rust_glass::prelude::*;

use crate::theme::{colors, rounded, spacing, typography};

pub fn text(ui: &mut Ui, position: Vec2, value: &str, size: f32, weight: Weight, color: Color) {
    let layout = ui.layout_text(value, &TextStyle::new(size).weight(weight));
    ui.painter().text(position, &layout, color);
}

pub fn fitted(value: &str, width: f32, size: f32) -> String {
    let max = (width / (size * 0.52)).max(2.0) as usize;
    let count = value.chars().count();
    if count <= max {
        return value.to_string();
    }
    let mut result = value
        .chars()
        .take(max.saturating_sub(1))
        .collect::<String>();
    result.push('…');
    result
}

pub fn cover(ui: &mut Ui, area: Rect, image: Option<ImageId>, radius: f32, dark: bool) {
    if let Some(image) = image {
        let source_aspect = 1.0_f32;
        let target_aspect = (area.width() / area.height().max(1.0)).max(0.01);
        let uv = if target_aspect > source_aspect {
            let visible = (source_aspect / target_aspect).min(1.0);
            let inset = (1.0 - visible) * 0.5;
            rect(0.0, inset, 1.0, visible)
        } else {
            let visible = (target_aspect / source_aspect).min(1.0);
            let inset = (1.0 - visible) * 0.5;
            rect(inset, 0.0, visible, 1.0)
        };
        ui.painter()
            .image(area, Corner::Radius(radius), image, uv, Color::WHITE);
    } else {
        ui.painter()
            .fill(area, Corner::Radius(radius), colors::grouped(dark));
        ui.painter().icon(
            area.center(),
            area.width().min(area.height()) * 0.32,
            Icon::Music,
            colors::secondary(dark),
        );
    }
}

fn accessible(ui: &mut Ui, response: &Response, label: &str, corner: Corner) {
    ui.ctx.focusable(response.id);
    if let Some(node) = ui.access(response.id, Role::Button, response.rect) {
        node.label(label);
    }
    if response.hovered {
        ui.ctx.cursor = rust_glass::context::Cursor::Pointer;
    }
    ui.focus_ring(response.id, response.rect, corner);
}

pub fn genre_tile(ui: &mut Ui, title: &str, color: Color, icon: Icon) -> Response {
    let width = ui.available_width();
    let height = (width / 1.75).clamp(88.0, 156.0);
    let response = ui.allocate_response(vec2(width, height), Sense::Click);
    accessible(ui, &response, title, Corner::Radius(rounded::TILE));
    let hover = ui.ctx.animate_bool(
        response.id.with("genre-hover"),
        response.hovered,
        Tuning::SNAP,
    );
    let area = response.rect.expand(hover * 1.5);
    ui.painter()
        .fill(area, Corner::Radius(rounded::TILE), color);
    ui.painter().icon(
        vec2(area.max.x - height * 0.30, area.min.y + height * 0.42),
        height * 0.92,
        icon,
        Color::white(0.18),
    );
    ui.painter().icon(
        vec2(area.max.x - height * 0.64, area.min.y + height * 0.18),
        height * 0.42,
        icon,
        Color::white(0.10),
    );
    let label = fitted(title, width - 32.0, typography::TILE_LABEL);
    text(
        ui,
        vec2(area.min.x + 14.0, area.max.y - 34.0),
        &label,
        typography::TILE_LABEL,
        Weight::Bold,
        colors::LABEL_ON_COLOR,
    );
    response
}

pub fn album_card(
    ui: &mut Ui,
    title: &str,
    artist: &str,
    image: Option<ImageId>,
    dark: bool,
) -> Response {
    let width = ui.available_width();
    let response = ui.allocate_response(vec2(width, width + 62.0), Sense::Click);
    accessible(ui, &response, title, Corner::Radius(rounded::COVER));
    if !response.rect.intersects(&ui.clip) {
        return response;
    }
    let hover = ui.ctx.animate_bool(
        response.id.with("album-hover"),
        response.hovered,
        Tuning::SNAP,
    );
    let artwork = rect(response.rect.min.x, response.rect.min.y, width, width);
    cover(ui, artwork, image, rounded::COVER, dark);
    if hover > 0.01 {
        ui.painter().fill(
            artwork,
            Corner::Radius(rounded::COVER),
            Color::white(hover * 0.08),
        );
    }
    text(
        ui,
        response.rect.min + vec2(0.0, width + 10.0),
        &fitted(title, width, 15.0),
        15.0,
        Weight::Semibold,
        colors::label(dark),
    );
    text(
        ui,
        response.rect.min + vec2(0.0, width + 34.0),
        &fitted(artist, width, 14.0),
        14.0,
        Weight::Regular,
        colors::secondary(dark),
    );
    response
}

/// What a track row shows.
pub struct TrackRow<'a> {
    pub title: &'a str,
    pub artist: &'a str,
    pub album: &'a str,
    pub duration: &'a str,
    pub info: &'a am_core::TrackInfo,
    /// The catalog badge, or the measured one of a local file.
    pub audio: Option<am_core::AudioBadge>,
    /// Upload state of a local track on its way to the cloud library.
    pub upload: Option<UploadBadge>,
    /// A complete offline copy is registered for this Apple track.
    pub downloaded: bool,
    /// Whether this is the current track and it is actually playing.
    pub playing: bool,
}

/// The upload state of a local track, drawn where the duration sits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UploadBadge {
    /// The file is on its way to Apple's servers: a spinning arc.
    Uploading,
    /// Apple took the track in: a settled check.
    Done,
}

/// Height of a track row: the cover plus a hair of air, as in Apple Music.
pub const TRACK_ROW: f32 = 48.0;

/// Widths from which the genre column and the format name have room.
const GENRE_FROM: f32 = 680.0;
const FORMAT_NAME_FROM: f32 = 520.0;

/// Returns the row and whether the artist name was clicked.
pub fn track_row(
    ui: &mut Ui,
    row: &TrackRow<'_>,
    image: Option<ImageId>,
    active: bool,
    dark: bool,
) -> (Response, bool) {
    let width = ui.available_width();
    let response = ui.allocate_response(vec2(width, TRACK_ROW), Sense::Click);
    accessible(ui, &response, row.title, Corner::Radius(8.0));
    if !response.rect.intersects(&ui.clip) {
        return (response, false);
    }
    if response.hovered {
        ui.painter().fill(
            response.rect,
            Corner::Radius(8.0),
            colors::label(dark).alpha(0.045),
        );
    }
    let artwork = rect(
        response.rect.min.x + 4.0,
        response.rect.min.y + 4.0,
        40.0,
        40.0,
    );
    cover(ui, artwork, image, rounded::SMALL_COVER, dark);
    let secondary = colors::secondary(dark);
    let accent = crate::song_tone::accent(colors::SYSTEM_BLUE);
    let top = response.rect.min.y;

    // Columns from the right: play, duration, format, genre.
    let mut right = response.rect.max.x - 42.0;
    if let Some(upload) = row.upload {
        draw_upload_badge(ui, vec2(right - 18.0, top + 24.0), upload);
    } else if !row.duration.is_empty() {
        let layout = ui.layout_text(row.duration, &TextStyle::new(13.0));
        ui.painter()
            .text(vec2(right - layout.size.x, top + 16.0), &layout, secondary);
        right -= 56.0;
    }
    let named = width >= FORMAT_NAME_FROM;
    // Give the upload spinner/check more air before the audio label.
    let upload_gap = if row.upload.is_some() { 24.0 } else { 0.0 };
    right -= (if named { 96.0 } else { 30.0 }) + upload_gap;
    if let Some(audio) = row.audio {
        use am_core::AudioBadge;
        let (glyph, name) = match audio {
            AudioBadge::Lossless => (&crate::glyphs::LOSSLESS, "Lossless"),
            AudioBadge::HiResLossless => (&crate::glyphs::LOSSLESS, "Hi-Res"),
            AudioBadge::DolbyAtmos => (&crate::glyphs::DOLBY, "Atmos"),
        };
        glyph.draw(ui, vec2(right, top + 19.0), 10.0, secondary);
        if named {
            let x = right + glyph.width(10.0) + 5.0;
            text(
                ui,
                vec2(x, top + 16.0),
                name,
                12.0,
                Weight::Regular,
                secondary,
            );
        }
    }
    if width >= GENRE_FROM {
        right -= 132.0;
        if let Some(genre) = &row.info.genre {
            text(
                ui,
                vec2(right, top + 16.0),
                &fitted(genre, 120.0, 13.0),
                13.0,
                Weight::Regular,
                secondary,
            );
        }
    }

    let left = response.rect.min.x + 56.0;
    let text_width = (right - left - 12.0).max(40.0);
    let explicit_badge = if row.info.explicit { 17.0 } else { 0.0 };
    let download_badge = if row.downloaded { 17.0 } else { 0.0 };
    let badge = explicit_badge + download_badge;
    let title = fitted(row.title, text_width - badge, 15.0);
    let layout = ui.layout_text(&title, &TextStyle::new(15.0).weight(Weight::Semibold));
    ui.painter().text(
        vec2(left, top + 6.0),
        &layout,
        if active { accent } else { colors::label(dark) },
    );
    if row.info.explicit {
        let at = vec2(left + layout.size.x + 6.0, top + 10.0);
        crate::glyphs::EXPLICIT.draw(ui, at, 11.0, secondary);
    }
    if row.downloaded {
        let at = vec2(left + layout.size.x + explicit_badge + 6.0, top + 10.0);
        ui.painter().icon(at, 11.0, Icon::Download, secondary);
    }

    let mut artist_clicked = false;
    let artist = fitted(row.artist, text_width, 13.0);
    let layout = ui.layout_text(&artist, &TextStyle::new(13.0));
    if !artist.is_empty() {
        // Registered after the row, so it takes the click over it.
        let area = rect(left, top + 25.0, layout.size.x, 20.0);
        let link = ui.interact(response.id.with("artist"), area, Sense::Click);
        ui.ctx.access_label(link.id, row.artist);
        artist_clicked = link.clicked;
        let color = if link.hovered {
            colors::label(dark)
        } else {
            secondary
        };
        ui.painter().text(vec2(left, top + 26.0), &layout, color);
        if link.hovered {
            ui.painter().fill(
                rect(left, top + 43.0, layout.size.x, 1.0),
                Corner::Radius(0.0),
                color,
            );
        }
    }
    let rest = text_width - layout.size.x;
    if !row.album.is_empty() && rest > 40.0 {
        let album = format!(" \u{b7} {}", row.album);
        text(
            ui,
            vec2(left + layout.size.x, top + 26.0),
            &fitted(&album, rest, 13.0),
            13.0,
            Weight::Regular,
            secondary,
        );
    }

    if active {
        playing_indicator(
            ui,
            response.id.with("playing"),
            rect(
                response.rect.max.x - 34.0,
                response.rect.center().y - 10.0,
                24.0,
                20.0,
            ),
            row.playing,
            accent,
        );
    } else {
        ui.painter().icon(
            vec2(response.rect.max.x - 22.0, response.rect.center().y),
            20.0,
            Icon::Play,
            colors::label(dark),
        );
    }
    (response, artist_clicked)
}

/// Three animated bars identify the track currently being played. Paused
/// tracks keep a quiet, static indicator instead of running the animation.
pub fn playing_indicator(ui: &mut Ui, _id: Id, area: Rect, playing: bool, color: Color) {
    let time = ui.ctx.time;
    if playing {
        ui.ctx
            .request_repaint_after(std::time::Duration::from_millis(16));
    }
    for bar in 0..3 {
        let phase = time * 5.0 + bar as f64 * 1.7;
        let wave = if playing {
            0.5 + 0.5 * phase.sin()
        } else {
            [0.25, 0.65, 0.4][bar]
        };
        let height = 5.0 + wave as f32 * 12.0;
        let x = area.min.x + bar as f32 * 8.0;
        ui.painter().fill(
            rect(x, area.center().y - height * 0.5, 4.0, height),
            Corner::Capsule,
            color,
        );
    }
}

/// The hairline between track rows, with no space around it.
pub fn track_divider(ui: &mut Ui) {
    let width = ui.available_width();
    let area = ui.allocate(vec2(width, 1.0));
    ui.painter().fill(
        rect(area.min.x + 56.0, area.min.y, (width - 56.0).max(0.0), 1.0),
        0.0,
        colors::GLASS_DIVIDER,
    );
}

pub fn divider(ui: &mut Ui) {
    let width = ui.available_width();
    let area = ui.allocate(vec2(width, 1.0));
    ui.painter().fill(
        rect(area.min.x + 64.0, area.min.y, (width - 64.0).max(0.0), 1.0),
        0.0,
        colors::GLASS_DIVIDER,
    );
    ui.space(spacing::SM);
}

pub fn solid_button(ui: &mut Ui, label: &str, icon: Icon, width: f32) -> Response {
    let accent = ui.ctx.theme.accent;
    let height = ui.ctx.theme.control_height;
    let body = ui.ctx.theme.body_size;
    // Black disappears into the dark canvas.
    ui.ctx.theme.accent = crate::song_tone::fill(if ui.ctx.theme.dark {
        colors::SYSTEM_BLUE
    } else {
        colors::ACTION_BLACK
    });
    ui.ctx.theme.control_height = 56.0;
    ui.ctx.theme.body_size = typography::BUTTON;
    let response = ui.add(Button::new(label).icon(icon).prominent().width(width));
    ui.ctx.theme.accent = accent;
    ui.ctx.theme.control_height = height;
    ui.ctx.theme.body_size = body;
    response
}

pub fn plain_icon(ui: &mut Ui, icon: Icon) -> Response {
    let accent = ui.ctx.theme.accent;
    ui.ctx.theme.accent = crate::song_tone::text(ui.surface.text_color());
    let response = ui.add(Button::icon_only(icon).plain());
    ui.ctx.theme.accent = accent;
    response
}

pub fn plain_button(ui: &mut Ui, label: &str, icon: Icon) -> Response {
    let accent = ui.ctx.theme.accent;
    ui.ctx.theme.accent = crate::song_tone::text(ui.surface.text_color());
    let response = ui.add(Button::new(label).icon(icon).plain());
    ui.ctx.theme.accent = accent;
    response
}

pub struct SearchEdit {
    pub response: Response,
    pub submitted: bool,
}

pub fn search_field(ui: &mut Ui, query: &mut String, width: f32) -> SearchEdit {
    let id = ui.make_id("search-field-had-focus");
    let had_focus: bool = ui.ctx.get(id);
    let height = ui.ctx.theme.control_height;
    ui.ctx.theme.control_height = 48.0;
    let response = ui.add(
        TextEdit::new(query)
            .hint("Artisti, brani, testi e altro")
            .search()
            .width(width),
    );
    ui.ctx.theme.control_height = height;
    let submitted = had_focus && !response.focused && ui.ctx.input.take_key(Key::Enter);
    ui.ctx.set(id, response.focused);
    SearchEdit {
        response,
        submitted,
    }
}

pub fn playback_progress(ui: &mut Ui, area: Rect, value: f32, dark: bool) {
    ui.painter()
        .fill(area, Corner::Capsule, colors::label(dark).alpha(0.10));
    let fill = rect(
        area.min.x,
        area.min.y,
        area.width() * value.clamp(0.0, 1.0),
        area.height(),
    );
    if fill.width() > 0.1 {
        ui.painter().fill(
            fill,
            Corner::Capsule,
            crate::song_tone::accent(colors::SYSTEM_BLUE),
        );
    }
}

pub fn empty_state(ui: &mut Ui, title: &str, subtitle: &str, dark: bool) {
    let width = ui.available_width();
    let area = ui.allocate(vec2(width, 168.0));
    ui.painter()
        .fill(area, Corner::Radius(rounded::TILE), colors::grouped(dark));
    ui.painter().icon(
        vec2(area.center().x, area.min.y + 42.0),
        34.0,
        Icon::Music,
        colors::secondary(dark),
    );
    let title_layout = ui.layout_text(
        title,
        &TextStyle::new(20.0)
            .weight(Weight::Semibold)
            .wrap((width - 40.0).max(40.0))
            .align(rust_glass::text::TextAlign::Center),
    );
    ui.painter().text_centered(
        rect(area.min.x + 20.0, area.min.y + 72.0, width - 40.0, 30.0),
        &title_layout,
        colors::label(dark),
        1.0,
    );
    let subtitle_layout = ui.layout_text(
        subtitle,
        &TextStyle::new(14.0)
            .wrap((width - 40.0).max(40.0))
            .align(rust_glass::text::TextAlign::Center),
    );
    ui.painter().text_centered(
        rect(area.min.x + 20.0, area.min.y + 110.0, width - 40.0, 42.0),
        &subtitle_layout,
        colors::secondary(dark),
        1.0,
    );
}

pub fn page_title(ui: &mut Ui, title: &str, subtitle: Option<&str>, dark: bool) {
    ui.styled_text(
        title,
        TextStyle::new(typography::TITLE_LARGE).weight(Weight::Bold),
        colors::label(dark),
    );
    if let Some(subtitle) = subtitle {
        ui.space(spacing::XS);
        ui.styled_text(
            subtitle,
            TextStyle::new(typography::META),
            colors::secondary(dark),
        );
    }
    ui.space(spacing::XL);
}

pub fn section_title(ui: &mut Ui, title: &str, dark: bool) {
    ui.styled_text(
        title,
        TextStyle::new(typography::SUBTITLE).weight(Weight::Bold),
        colors::label(dark),
    );
    ui.space(spacing::MD);
}

/// The two states of an upload, drawn Apple's way: a spinning arc while the
/// file is in flight, a filled check when the cloud library has taken it.
pub(crate) fn draw_upload_badge(ui: &mut Ui, center: Vec2, upload: UploadBadge) {
    let accent = crate::song_tone::accent(colors::SYSTEM_BLUE);
    match upload {
        UploadBadge::Uploading => {
            // The arc turns once a second, its tail fading out like the
            // iOS activity spinner.
            let t = ui.ctx.time as f32;
            let phase = t.fract() * std::f32::consts::TAU;
            ui.painter().arc(
                center,
                6.5,
                2.0,
                phase,
                std::f32::consts::TAU * 0.72,
                accent.alpha(0.10),
                accent,
            );
            ui.ctx.request_repaint();
        }
        UploadBadge::Done => {
            let size = 14.0;
            let rect = Rect::from_center_size(center, Vec2::splat(size));
            ui.painter().fill(rect, Corner::Radius(size / 2.0), accent);
            // The check: two strokes meeting at the lower third.
            let left = vec2(center.x - 3.2, center.y + 0.2);
            let mid = vec2(center.x - 0.8, center.y + 2.8);
            let tip = vec2(center.x + 3.6, center.y - 2.4);
            ui.painter().line(left, mid, 1.8, Color::WHITE);
            ui.painter().line(mid, tip, 1.8, Color::WHITE);
        }
    }
}
