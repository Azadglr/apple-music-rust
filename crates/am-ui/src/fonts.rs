//! The Apple fonts shipped inside the program.

use rust_glass::text::TextEngine;

include!(concat!(env!("OUT_DIR"), "/fonts.rs"));

/// Loads the embedded fonts and makes San Francisco the interface font.
/// Whatever is missing keeps the system font.
pub fn install(text: &mut TextEngine) {
    for bytes in FONTS {
        text.add_static_font(bytes);
    }
    if text.has_family("SF Pro Text") {
        text.sans = "SF Pro Text".into();
    }
    if text.has_family("SF Pro Display") {
        text.display = Some("SF Pro Display".into());
    }
    if text.has_family("SF Mono") {
        text.mono = "SF Mono".into();
    }
}
