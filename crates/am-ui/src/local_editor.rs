//! The form that adds a local file to the library with fields chosen by hand,
//! and corrects one already there.

use std::path::{Path, PathBuf};

use am_local::CustomTrack;
use rust_glass::icon::Icon;

use crate::{App, Message, Screen, Task};

pub(crate) const AUDIO: [&str; 9] = [
    "flac", "m4a", "alac", "mp3", "aac", "wav", "aiff", "ogg", "opus",
];
const IMAGES: [&str; 4] = ["png", "jpg", "jpeg", "webp"];

/// What is typed in the form.
#[derive(Debug, Clone, Default)]
pub struct LocalEditor {
    pub audio: String,
    /// A newly chosen cover; empty keeps the current or embedded one.
    pub cover: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_artist: String,
    pub composer: String,
    pub genre: String,
    pub year: String,
    pub track_number: String,
    pub disc_number: String,
    pub comment: String,
    /// The track is already in the library.
    pub editing: bool,
}

/// The text fields after the two file paths, in the order they are shown.
pub(crate) const FIELDS: [(Field, &str); 10] = [
    (Field::Title, "Titolo"),
    (Field::Artist, "Artista"),
    (Field::Album, "Album"),
    (Field::AlbumArtist, "Artista dell'album"),
    (Field::Composer, "Autore / compositore"),
    (Field::Genre, "Genere"),
    (Field::Year, "Anno"),
    (Field::TrackNumber, "Numero traccia"),
    (Field::DiscNumber, "Numero disco"),
    (Field::Comment, "Commento"),
];

#[derive(Debug, Clone, Copy)]
pub enum Field {
    Audio,
    Cover,
    Title,
    Artist,
    Album,
    AlbumArtist,
    Composer,
    Genre,
    Year,
    TrackNumber,
    DiscNumber,
    Comment,
}

impl LocalEditor {
    pub(crate) fn get(&self, field: Field) -> &str {
        match field {
            Field::Audio => &self.audio,
            Field::Cover => &self.cover,
            Field::Title => &self.title,
            Field::Artist => &self.artist,
            Field::Album => &self.album,
            Field::AlbumArtist => &self.album_artist,
            Field::Composer => &self.composer,
            Field::Genre => &self.genre,
            Field::Year => &self.year,
            Field::TrackNumber => &self.track_number,
            Field::DiscNumber => &self.disc_number,
            Field::Comment => &self.comment,
        }
    }

    fn set(&mut self, field: Field, value: String) {
        *match field {
            Field::Audio => &mut self.audio,
            Field::Cover => &mut self.cover,
            Field::Title => &mut self.title,
            Field::Artist => &mut self.artist,
            Field::Album => &mut self.album,
            Field::AlbumArtist => &mut self.album_artist,
            Field::Composer => &mut self.composer,
            Field::Genre => &mut self.genre,
            Field::Year => &mut self.year,
            Field::TrackNumber => &mut self.track_number,
            Field::DiscNumber => &mut self.disc_number,
            Field::Comment => &mut self.comment,
        } = value;
    }

    fn from_track(track: CustomTrack, editing: bool) -> Self {
        let number = |n: Option<u32>| n.map(|n| n.to_string()).unwrap_or_default();
        Self {
            audio: track.audio.display().to_string(),
            cover: String::new(),
            title: track.title,
            artist: track.artist,
            album: track.album,
            album_artist: track.album_artist,
            composer: track.composer,
            genre: track.genre,
            year: number(track.year),
            track_number: number(track.track_number),
            disc_number: number(track.disc_number),
            comment: track.comment,
            editing,
        }
    }

    fn to_track(&self) -> Result<CustomTrack, String> {
        let number = |value: &str, label: &str| {
            let value = value.trim();
            if value.is_empty() {
                return Ok(None);
            }
            value
                .parse::<u32>()
                .map(Some)
                .map_err(|_| format!("{label}: scrivi solo un numero"))
        };
        let audio = unquoted(&self.audio);
        if audio.is_empty() {
            return Err("Scegli un file audio".into());
        }
        let cover = unquoted(&self.cover);
        Ok(CustomTrack {
            audio: PathBuf::from(audio),
            cover: (!cover.is_empty()).then(|| PathBuf::from(cover)),
            title: self.title.clone(),
            artist: self.artist.clone(),
            album: self.album.clone(),
            album_artist: self.album_artist.clone(),
            composer: self.composer.clone(),
            genre: self.genre.clone(),
            comment: self.comment.clone(),
            year: number(&self.year, "Anno")?,
            track_number: number(&self.track_number, "Numero traccia")?,
            disc_number: number(&self.disc_number, "Numero disco")?,
        })
    }
}

/// Explorer's "copy as path" wraps the path in quotes.
fn unquoted(path: &str) -> &str {
    path.trim().trim_matches('"')
}

fn has_extension(path: &Path, list: &[&str]) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| list.contains(&e.to_ascii_lowercase().as_str()))
}

#[derive(Debug, Clone)]
pub enum EditorMessage {
    Changed(Field, String),
    BrowseAudio,
    BrowseCover,
    /// Fill the form from the tags of the file in the path field.
    ReadFile,
    Picked(Field, Option<PathBuf>),
    Dropped(PathBuf),
    Edit(i64),
    Loaded(Result<Box<LocalEditor>, String>),
    Save,
    Saved(Result<(), String>),
    Remove(i64),
}

impl App {
    pub(crate) fn update_local_editor(&mut self, message: EditorMessage) -> Task<Message> {
        match message {
            EditorMessage::Changed(field, value) => self.local_editor.set(field, value),
            EditorMessage::BrowseAudio => return pick(Field::Audio),
            EditorMessage::BrowseCover => return pick(Field::Cover),
            EditorMessage::Picked(_, None) => {}
            EditorMessage::Picked(Field::Audio, Some(path)) => return self.read_local_file(path),
            EditorMessage::Picked(field, Some(path)) => {
                self.local_editor.set(field, path.display().to_string());
            }
            EditorMessage::ReadFile => {
                let path = PathBuf::from(unquoted(&self.local_editor.audio));
                return self.read_local_file(path);
            }
            EditorMessage::Dropped(path) => {
                if has_extension(&path, &AUDIO) {
                    let open = self.navigate(Screen::ImportTrack);
                    return Task::batch([open, self.read_local_file(path)]);
                }
                if self.screen == Screen::ImportTrack && has_extension(&path, &IMAGES) {
                    self.local_editor.cover = path.display().to_string();
                }
            }
            EditorMessage::Edit(row) => {
                let open = self.navigate(Screen::ImportTrack);
                self.local_editor = LocalEditor::default();
                let catalog = self.services.catalog.clone_refs();
                let db = catalog.db().clone();
                let load = Task::perform(
                    async move {
                        let path = catalog.local_path(row).await.map_err(|e| e.to_string())?;
                        am_local::load_custom(&db, &path)
                            .await
                            .map(|track| Box::new(LocalEditor::from_track(track, true)))
                            .map_err(|e| e.to_string())
                    },
                    |result| Message::Editor(EditorMessage::Loaded(result)),
                );
                return Task::batch([open, load]);
            }
            EditorMessage::Loaded(Ok(editor)) => {
                // A cover chosen while the file was being read stays.
                let cover = std::mem::take(&mut self.local_editor.cover);
                self.local_editor = *editor;
                self.local_editor.cover = cover;
                self.error = None;
            }
            EditorMessage::Loaded(Err(error)) => self.error = Some(error),
            EditorMessage::Save => {
                let form = match self.local_editor.to_track() {
                    Ok(form) => form,
                    Err(error) => {
                        self.error = Some(error);
                        return Task::none();
                    }
                };
                self.error = None;
                let db = self.services.catalog.db().clone();
                let covers = self.services.paths.data_dir.join("covers");
                return Task::perform(
                    async move {
                        am_local::save_custom(&db, &covers, &form)
                            .await
                            .map(|_| ())
                            .map_err(|e| e.to_string())
                    },
                    |result| Message::Editor(EditorMessage::Saved(result)),
                );
            }
            EditorMessage::Saved(Ok(())) => {
                // Solo un brano nuovo entra nel cloud: la modifica di uno
                // già caricato non ripete l'upload.
                let fresh = !self.local_editor.editing;
                let saved_path = self.local_editor.audio.clone();
                let connected = self.services.apple.read().is_some();
                self.local_editor = LocalEditor::default();
                let status = "Brano salvato nella libreria".to_string();
                self.status = Some(status.clone());
                self.notify(Icon::Check, status);
                let open = self.navigate(Screen::Songs);
                if fresh && connected && !saved_path.is_empty() {
                    let db = self.services.catalog.db().clone();
                    let catalog = self.services.catalog.clone_refs();
                    let find = Task::perform(
                        async move {
                            let rows = db
                                .list_local_tracks()
                                .await
                                .map_err(|e| e.to_string())?;
                            let row = rows
                                .into_iter()
                                .find(|r| r.path == saved_path)
                                .ok_or_else(|| "brano non trovato".to_string())?;
                            let id = format!("local:{}", row.id);
                            let tracks = catalog
                                .local_tracks()
                                .await
                                .map_err(|e| e.to_string())?;
                            tracks
                                .into_iter()
                                .find(|t| t.id.0 == id)
                                .ok_or_else(|| "brano non trovato".to_string())
                        },
                        |found| match found {
                            Ok(track) => Message::UploadToCloudThenAdd {
                                playlist: None,
                                track: Box::new(track),
                                front: false,
                                random: false,
                            },
                            Err(error) => Message::Scanned(Err(error)),
                        },
                    );
                    return Task::batch([open, Task::done(Message::RefreshLibrary), find]);
                }
                return Task::batch([open, Task::done(Message::RefreshLibrary)]);
            }
            EditorMessage::Saved(Err(error)) => self.error = Some(error),
            EditorMessage::Remove(row) => {
                let catalog = self.services.catalog.clone_refs();
                let db = catalog.db().clone();
                return Task::perform(
                    async move {
                        // The file itself stays where it is.
                        let path = catalog.local_path(row).await.map_err(|e| e.to_string())?;
                        db.delete_local_track(&path.display().to_string())
                            .await
                            .map_err(|e| e.to_string())?;
                        Ok("Brano rimosso dalla libreria".to_string())
                    },
                    Message::Scanned,
                );
            }
        }
        Task::none()
    }

    fn read_local_file(&mut self, path: PathBuf) -> Task<Message> {
        self.local_editor.audio = path.display().to_string();
        let db = self.services.catalog.db().clone();
        Task::perform(
            async move {
                am_local::load_custom(&db, &path)
                    .await
                    .map(|track| Box::new(LocalEditor::from_track(track, false)))
                    .map_err(|e| e.to_string())
            },
            |result| Message::Editor(EditorMessage::Loaded(result)),
        )
    }
}

/// Asks the system for a file, away from the interface thread.
fn pick(field: Field) -> Task<Message> {
    let (title, extensions): (&str, &[&str]) = match field {
        Field::Cover => ("Scegli la copertina", &IMAGES),
        _ => ("Scegli il file audio", &AUDIO),
    };
    let (sender, receiver) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let _ = sender.send(open_dialog(title, extensions));
    });
    Task::perform(async move { receiver.await.ok().flatten() }, move |path| {
        Message::Editor(EditorMessage::Picked(field, path))
    })
}

#[cfg(windows)]
fn open_dialog(title: &str, extensions: &[&str]) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::Com::{
        CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED,
    };
    use windows_sys::Win32::UI::Controls::Dialogs::{
        GetOpenFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST,
        OPENFILENAMEW,
    };

    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let pattern = extensions
        .iter()
        .map(|e| format!("*.{e}"))
        .collect::<Vec<_>>()
        .join(";");
    // Pairs of name and pattern, closed by an empty string.
    let filter = wide(&format!("File supportati\0{pattern}\0"));
    let title = wide(title);
    let mut file = vec![0u16; 32_768];

    // SAFETY: every pointer in the structure refers to a buffer that outlives
    // the call, and the file buffer's length is the one declared.
    unsafe {
        // The shell's extensions expect a single-threaded apartment.
        let com = CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
        let mut dialog: OPENFILENAMEW = std::mem::zeroed();
        dialog.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        dialog.lpstrFilter = filter.as_ptr();
        dialog.lpstrTitle = title.as_ptr();
        dialog.lpstrFile = file.as_mut_ptr();
        dialog.nMaxFile = file.len() as u32;
        dialog.Flags = OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;
        let chosen = GetOpenFileNameW(&mut dialog) != 0;
        if com >= 0 {
            CoUninitialize();
        }
        if !chosen {
            return None;
        }
    }
    let length = file.iter().position(|&c| c == 0)?;
    Some(std::ffi::OsString::from_wide(&file[..length]).into())
}

/// Elsewhere the path is typed or the file is dropped on the window.
#[cfg(not(windows))]
fn open_dialog(_title: &str, _extensions: &[&str]) -> Option<PathBuf> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_form_checks_numbers_and_strips_quotes() {
        let mut editor = LocalEditor {
            audio: "\"C:\\m\\a.mp3\"".into(),
            ..LocalEditor::default()
        };
        assert_eq!(
            editor.to_track().expect("form").audio,
            PathBuf::from("C:\\m\\a.mp3")
        );
        editor.year = "duemila".into();
        assert!(editor.to_track().is_err());
    }
}
