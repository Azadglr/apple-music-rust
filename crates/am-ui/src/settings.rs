//! What the Settings and Account pages ask for: folders, room on the disk,
//! listening counts.

use crate::lang::{fill, tr};
use std::path::PathBuf;
use std::time::Duration;

use am_audio::Transport;
use am_core::Track;

use crate::collections::{resolve, KIND};
use crate::{artwork_disk, App, Message, Screen, SourceSlot, Task};

/// Songs shown among the most played.
const MOST_PLAYED: u32 = 5;

/// Room taken on the disk, in bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Storage {
    pub covers: u64,
}

/// What was played on this computer.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Listening {
    pub plays: i64,
    pub most_played: Vec<(Track, i64)>,
}

impl App {
    /// Opens the song of now again, to go on with it in another format. What
    /// is on this computer stays in the one it has.
    fn reopen_in(&mut self, format: am_core::AudioFormat) -> Task<Message> {
        self.forget_transition();
        let Some(id) = self.now.as_ref().map(|track| track.id.0.clone()) else {
            return Task::none();
        };
        let here = am_catalog::is_local(&id) || self.is_downloaded(&id) || self.on_radio();
        if here || !matches!(self.transport, Transport::Playing | Transport::Paused) {
            return Task::none();
        }
        let Some(apple) = self.services.apple.read().clone() else {
            return Task::none();
        };
        let keys = self.services.key_source.clone();
        let cache = self.services.ram_cache.clone();
        Task::perform(
            async move {
                let opened = am_applemusic::AppleTrackSource::open(
                    &apple,
                    &id,
                    keys,
                    None,
                    format,
                    None,
                    Some(cache),
                );
                let source = SourceSlot::new();
                let error = match opened.await {
                    Ok(opened) => {
                        source.put(Box::new(opened));
                        None
                    }
                    Err(error) => Some(error.to_string()),
                };
                Message::FormatOpened {
                    id,
                    format,
                    source,
                    error,
                }
            },
            |message| message,
        )
    }

    pub(crate) fn format_opened(
        &mut self,
        id: &str,
        format: am_core::AudioFormat,
        source: &SourceSlot,
        error: Option<String>,
    ) {
        if let Some(error) = error {
            // The song goes on as it was; the next one will be in the new format.
            tracing::warn!(%error, "the song was not opened in another format");
            return;
        }
        let still = self.now.as_ref().is_some_and(|now| now.id.0 == id)
            && self.config().apple_music.format == format
            && matches!(self.transport, Transport::Playing | Transport::Paused);
        if let Some(source) = source.take().filter(|_| still) {
            let source = self.ruled(id, source);
            let position = Duration::from_millis(self.position_ms);
            self.services
                .engine
                .resume(source, position, self.transport);
        }
    }

    pub(crate) fn update_settings(&mut self, message: Message) -> Task<Message> {
        match message {
            // Taken by the next song: the one playing is not interrupted.
            Message::SetFormat(format) => {
                let before =
                    std::mem::replace(&mut self.services.config.lock().apple_music.format, format);
                if before == format {
                    return Task::none();
                }
                return self.reopen_in(format);
            }
            Message::SetTransition(transition) => {
                self.services.config.lock().audio.transition = transition;
            }
            Message::SetFade(seconds) => {
                let (least, most) = am_config::AudioConfig::FADES;
                self.services.config.lock().audio.fade_secs = seconds.clamp(least, most);
            }
            Message::SetMixLength(length) => {
                self.services.config.lock().audio.mix_length = length;
            }
            Message::ToggleResume => {
                let mut config = self.services.config.lock();
                config.audio.resume_last_queue = !config.audio.resume_last_queue;
            }
            Message::PickFolder => {
                return Task::perform(
                    crate::local_editor::pick_folder(tr("Scegli una cartella di musica")),
                    Message::FolderPicked,
                );
            }
            Message::RescanFolders => {
                let folders = self
                    .library
                    .local_folders
                    .iter()
                    .map(PathBuf::from)
                    .collect();
                return self.scan_folders(folders);
            }
            Message::MeasureStorage => {
                let covers = self.services.paths.artwork_cache.clone();
                return Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || Storage {
                            covers: artwork_disk::size(&covers),
                        })
                        .await
                        .unwrap_or_default()
                    },
                    Message::StorageMeasured,
                );
            }
            Message::StorageMeasured(storage) => self.storage = Some(storage),
            Message::ClearCovers => {
                let covers = self.services.paths.artwork_cache.clone();
                return Task::perform(
                    async move {
                        let clear = move || artwork_disk::prune(&covers, 0);
                        let _ = tokio::task::spawn_blocking(clear).await;
                    },
                    |()| Message::MeasureStorage,
                );
            }
            Message::OpenLogs => {
                if let Err(error) = am_platform::reveal_path(&self.services.paths.log_dir) {
                    self.error = Some(error.to_string());
                }
            }
            Message::ClearHistory => {
                let db = self.db();
                return Task::perform(
                    async move {
                        db.clear_history().await.map_err(|e| e.to_string())?;
                        crate::collections::load(db).await
                    },
                    Message::CollectionsLoaded,
                );
            }
            Message::LoadListening => {
                let db = self.db();
                return Task::perform(
                    async move {
                        let plays = db.play_count(KIND).await.map_err(|e| e.to_string())?;
                        let ids = db
                            .most_played(KIND, MOST_PLAYED)
                            .await
                            .map_err(|e| e.to_string())?;
                        let mut most_played = Vec::new();
                        for (id, count) in ids {
                            let track = resolve(&db, [id]).await?.pop();
                            most_played.extend(track.map(|track| (track, count)));
                        }
                        Ok(Listening { plays, most_played })
                    },
                    Message::ListeningLoaded,
                );
            }
            Message::ListeningLoaded(Ok(listening)) => self.listening = Some(listening),
            Message::ListeningLoaded(Err(error)) => {
                tracing::warn!(%error, "listening counts not available");
            }
            _ => {}
        }
        Task::none()
    }

    /// Adds the songs found in `folders` to the library.
    pub(crate) fn scan_folders(&mut self, folders: Vec<PathBuf>) -> Task<Message> {
        if folders.is_empty() {
            return Task::none();
        }
        let db = self.db();
        let library = self.services.config.lock().library.clone();
        let config = am_local::ScanConfig {
            extensions: library.extensions,
            min_file_bytes: library.min_file_bytes,
            max_depth: 24,
            max_files: 200_000,
        };
        Task::perform(
            async move {
                let (mut found, mut missing) = (0, Vec::new());
                for folder in folders {
                    match am_local::scan_folder(&db, &folder, &config).await {
                        Ok(report) => found += report.imported,
                        // One on a disk that is not connected must not stop the others.
                        Err(error) => missing.push(error.to_string()),
                    }
                }
                if !missing.is_empty() {
                    return Err(missing.join("\n"));
                }
                Ok(match found {
                    0 => tr("Nessun brano nuovo").to_string(),
                    1 => tr("Trovato 1 brano").to_string(),
                    found => fill("Trovati {0} brani", &[&found]),
                })
            },
            Message::Scanned,
        )
    }

    /// The engine measures itself only while its page is open.
    pub(crate) fn follow_diagnostics(&mut self) {
        let on = self.screen == Screen::Diagnostics;
        if self.debug != on {
            self.debug = on;
            self.services.engine.set_debug(on);
            if !on {
                self.stats = None;
            }
        }
    }
}
