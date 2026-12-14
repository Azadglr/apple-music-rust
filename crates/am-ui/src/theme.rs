//! Palette and widget styling.
//!
//! Colours are semantic tokens, not hex literals scattered through the views, so the
//! light and dark themes stay in step and a palette change is one edit.

use iced::widget::{button, container, text};
use iced::{Background, Border, Color, Theme};

/// Semantic colour slots.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    pub dark: bool,
    pub background: Color,
    pub surface: Color,
    pub raised: Color,
    pub text: Color,
    pub text_dim: Color,
    pub accent: Color,
    pub accent_text: Color,
    pub danger: Color,
    pub divider: Color,
    pub selection: Color,
}

impl Palette {
    pub fn dark() -> Self {
        Self {
            dark: true,
            background: Color::from_rgb(0.055, 0.055, 0.067),
            surface: Color::from_rgb(0.098, 0.098, 0.113),
            raised: Color::from_rgb(0.145, 0.145, 0.164),
            text: Color::from_rgb(0.96, 0.96, 0.97),
            text_dim: Color::from_rgb(0.62, 0.62, 0.66),
            accent: Color::from_rgb(0.98, 0.24, 0.42),
            accent_text: Color::WHITE,
            danger: Color::from_rgb(0.92, 0.32, 0.32),
            divider: Color::from_rgba(1.0, 1.0, 1.0, 0.10),
            selection: Color::from_rgba(0.98, 0.24, 0.42, 0.20),
        }
    }

    pub fn light() -> Self {
        Self {
            dark: false,
            background: Color::from_rgb(0.99, 0.99, 1.0),
            surface: Color::from_rgb(1.0, 1.0, 1.0),
            raised: Color::from_rgb(0.95, 0.95, 0.97),
            text: Color::from_rgb(0.09, 0.09, 0.11),
            text_dim: Color::from_rgb(0.42, 0.42, 0.46),
            accent: Color::from_rgb(0.85, 0.10, 0.26),
            accent_text: Color::WHITE,
            danger: Color::from_rgb(0.75, 0.16, 0.16),
            divider: Color::from_rgba(0.0, 0.0, 0.0, 0.10),
            selection: Color::from_rgba(0.85, 0.10, 0.26, 0.14),
        }
    }

    pub fn for_theme(theme: &Theme) -> Self {
        if theme.palette().background.r > 0.5 && theme.palette().background.g > 0.5 {
            Self::light()
        } else {
            Self::dark()
        }
    }
}

/// Builds the iced theme from the palette. The custom style keys below are read by
/// the named style functions.
pub fn theme(dark: bool) -> Theme {
    let palette = if dark {
        Palette::dark()
    } else {
        Palette::light()
    };
    let palette_value = iced::theme::Palette {
        background: palette.background,
        text: palette.text,
        primary: palette.accent,
        success: Color::from_rgb(0.30, 0.70, 0.45),
        danger: palette.danger,
    };
    Theme::custom(
        if dark {
            "apple-music-rust dark".to_string()
        } else {
            "apple-music-rust light".to_string()
        },
        palette_value,
    )
}

/// Window title.
pub fn title() -> &'static str {
    "Apple Music Rust"
}

/// Container style: page background.
pub fn page(theme: &Theme) -> container::Style {
    let p = Palette::for_theme(theme);
    container::Style {
        background: Some(Background::Color(p.background)),
        text_color: Some(p.text),
        ..container::Style::default()
    }
}

/// Container style: sidebar / player surface.
pub fn surface(theme: &Theme) -> container::Style {
    let p = Palette::for_theme(theme);
    container::Style {
        background: Some(Background::Color(p.surface)),
        text_color: Some(p.text),
        ..container::Style::default()
    }
}

/// Container style: elevated card.
pub fn card(theme: &Theme) -> container::Style {
    let p = Palette::for_theme(theme);
    container::Style {
        background: Some(Background::Color(p.raised)),
        text_color: Some(p.text),
        border: Border {
            radius: 10.0.into(),
            ..Border::default()
        },
        ..container::Style::default()
    }
}

/// Container style: one hairline below.
pub fn divider(theme: &Theme) -> container::Style {
    let p = Palette::for_theme(theme);
    container::Style {
        background: Some(Background::Color(p.divider)),
        ..container::Style::default()
    }
}

/// Button style: flat, transparent until hovered.
pub fn flat(theme: &Theme, status: button::Status) -> button::Style {
    let p = Palette::for_theme(theme);
    let mut style = button::Style {
        text_color: p.text,
        ..button::Style::default()
    };
    match status {
        button::Status::Hovered | button::Status::Pressed => {
            style.background = Some(Background::Color(p.raised));
            style.border = Border {
                radius: 8.0.into(),
                ..Border::default()
            };
        }
        button::Status::Disabled => style.text_color = p.text_dim,
        button::Status::Active => {}
    }
    style
}

/// Button style: accented call to action.
pub fn primary(theme: &Theme, status: button::Status) -> button::Style {
    let p = Palette::for_theme(theme);
    let mut style = button::Style {
        background: Some(Background::Color(p.accent)),
        text_color: p.accent_text,
        border: Border {
            radius: 8.0.into(),
            ..Border::default()
        },
        ..button::Style::default()
    };
    if matches!(status, button::Status::Hovered | button::Status::Pressed) {
        style.background = Some(Background::Color(Color {
            a: 0.85,
            ..p.accent
        }));
    }
    if matches!(status, button::Status::Disabled) {
        style.background = Some(Background::Color(p.raised));
        style.text_color = p.text_dim;
    }
    style
}

/// Text style helper: dimmed label.
pub fn dim(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(Palette::for_theme(theme).text_dim),
    }
}

/// Text style helper: accent.
pub fn accent(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(Palette::for_theme(theme).accent),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palettes_are_contrasting() {
        let dark = Palette::dark();
        assert!(dark.background.r < dark.text.r);
        let light = Palette::light();
        assert!(light.background.r > light.text.r);
    }

    #[test]
    fn theme_selection_matches_request() {
        assert!(!Palette::for_theme(&theme(false)).dark);
        assert!(Palette::for_theme(&theme(true)).dark);
    }
}
