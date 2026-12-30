//! What `arboard` offers, for a system with no clipboard (tvOS): every call fails.

use std::borrow::Cow;
use std::path::PathBuf;

/// There is no clipboard.
#[derive(Debug)]
pub struct Error;

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("this system has no clipboard")
    }
}

impl std::error::Error for Error {}

/// A copied picture.
pub struct ImageData<'a> {
    pub width: usize,
    pub height: usize,
    pub bytes: Cow<'a, [u8]>,
}

pub struct Clipboard;

impl Clipboard {
    pub fn new() -> Result<Self, Error> {
        Err(Error)
    }

    pub fn set_text(&mut self, _text: impl Into<String>) -> Result<(), Error> {
        Err(Error)
    }

    pub fn get_text(&mut self) -> Result<String, Error> {
        Err(Error)
    }

    pub fn get_image(&mut self) -> Result<ImageData<'static>, Error> {
        Err(Error)
    }

    pub fn get(&mut self) -> Get {
        Get
    }
}

pub struct Get;

impl Get {
    pub fn file_list(self) -> Result<Vec<PathBuf>, Error> {
        Err(Error)
    }
}
