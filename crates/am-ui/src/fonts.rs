//! The Apple fonts: compiled into the program, installed on the computer, or taken
//! from Apple by `apple_fonts`.

use std::path::Path;

use rust_glass::text::TextEngine;

use crate::apple_fonts;

include!(concat!(env!("OUT_DIR"), "/fonts.rs"));

/// Loads the embedded fonts and those in `folder`, and makes San Francisco the
/// interface font. Whatever is missing keeps the system font. Returns whether San
/// Francisco is there.
pub fn install(text: &mut TextEngine, folder: &Path) -> bool {
    for bytes in FONTS {
        text.add_static_font(bytes);
    }
    if !(text.has_family("SF Pro Text") && text.has_family("SF Pro Display")) {
        let files = [apple_fonts::TEXT, apple_fonts::DISPLAY].map(|name| folder.join(name));
        if files.iter().all(|file| file.is_file()) {
            text.add_font_file(&files[0], Some("SF Pro Text"));
            text.add_font_file(&files[1], Some("SF Pro Display"));
        }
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
    text.has_family("SF Pro Text")
}
