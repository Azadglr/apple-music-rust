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

pub fn track_row(
    ui: &mut Ui,
    title: &str,
    subtitle: &str,
    meta: &str,
    image: Option<ImageId>,
    active: bool,
    dark: bool,
) -> Response {
    let width = ui.available_width();
    let response = ui.allocate_response(vec2(width, 64.0), Sense::Click);
    accessible(ui, &response, title, Corner::Radius(14.0));
    if !response.rect.intersects(&ui.clip) {
        return response;
    }
    if response.hovered {
        ui.painter().fill(
            response.rect,
            Corner::Radius(14.0),
            colors::label(dark).alpha(0.045),
        );
    }
    let artwork = rect(
        response.rect.min.x + 4.0,
        response.rect.min.y + 8.0,
        48.0,
        48.0,
    );
    cover(ui, artwork, image, rounded::SMALL_COVER, dark);
    let right = if meta.is_empty() { 48.0 } else { 92.0 };
    let title_width = (width - 64.0 - right).max(40.0);
    text(
        ui,
        response.rect.min + vec2(64.0, 10.0),
        &fitted(title, title_width, 15.0),
        15.0,
        Weight::Semibold,
        if active {
            crate::song_tone::accent(colors::SYSTEM_BLUE)
        } else {
            colors::label(dark)
        },
    );
    text(
        ui,
        response.rect.min + vec2(64.0, 35.0),
        &fitted(subtitle, title_width, 13.0),
        13.0,
        Weight::Regular,
        colors::secondary(dark),
    );
    if !meta.is_empty() {
        let layout = ui.layout_text(meta, &TextStyle::new(13.0));
        ui.painter().text(
            vec2(
                response.rect.max.x - layout.size.x - 42.0,
                response.rect.min.y + 24.0,
            ),
            &layout,
            colors::secondary(dark),
        );
    }
    ui.painter().icon(
        vec2(response.rect.max.x - 22.0, response.rect.center().y),
        20.0,
        if active { Icon::Music } else { Icon::Play },
        if active {
            crate::song_tone::accent(colors::SYSTEM_BLUE)
        } else {
            colors::label(dark)
        },
    );
    response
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
