//! What the menu of a track does beyond playing it: the pins of the account,
//! "Suggest less like this", and the data behind the Properties window.

use am_core::Track;
use rust_glass::icon::Icon;
use serde::{Deserialize, Serialize};

use crate::{App, Message, Task};

/// The values the Properties window keeps for a track that its tags have no
/// place for. They are saved on this computer only: Apple offers no field for
/// them, so no other device sees them.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TrackProps {
    pub use_work_movement: bool,
    pub compilation: bool,
    pub show_composer_everywhere: bool,
    pub grouping: String,
    /// 0 to 5 stars.
    pub rating: u8,
    pub bpm: String,
    pub media_kind: usize,
    pub start_on: bool,
    pub start: String,
    pub stop_on: bool,
    pub stop: String,
    pub remember_position: bool,
    pub skip_when_shuffling: bool,
    /// -100 to 100, like the volume adjust of iTunes.
    pub volume_adjust: f32,
    pub equalizer: usize,
    pub sort_title: String,
    pub sort_album: String,
    pub sort_artist: String,
    pub sort_album_artist: String,
    pub sort_composer: String,
    /// Lyrics written by hand: they replace the ones of Apple on this PC.
    pub lyrics: String,
}

/// Everything the Properties window shows about one track.
#[derive(Debug, Clone, PartialEq)]
pub struct PropertiesData {
    pub track: Track,
    pub props: TrackProps,
    pub plays: i64,
    pub last_play: Option<String>,
    /// Facts of a file of this computer; `None` for a song of Apple Music.
    pub local: Option<LocalFacts>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LocalFacts {
    pub path: String,
    pub size_bytes: u64,
    pub album_artist: Option<String>,
    pub genre: Option<String>,
    pub year: Option<u32>,
    pub composer: Option<String>,
    pub comment: Option<String>,
}

#[derive(Debug, Clone)]
pub enum TrackMenuMessage {
    /// Pins (`pin` true) or unpins a library song on the account.
    Pin {
        id: String,
        pin: bool,
    },
    Pinned {
        id: String,
        pin: bool,
        result: Result<(), String>,
    },
    PinsLoaded(Vec<String>),
    SuggestLess(Box<Track>),
    SuggestedLess {
        title: String,
        result: Result<(), String>,
    },
    /// Adds the track at a random place of an account playlist.
    AddRandomToAccount {
        playlist: String,
        track: Box<Track>,
    },
    AddedRandom(Result<String, String>),
    Properties(Box<Track>),
    PropertiesLoaded(Box<PropertiesData>),
    SaveProperties {
        track_id: String,
        props: Box<TrackProps>,
    },
    PropertiesSaved(Result<String, String>),
}

impl App {
    /// Whether the account has `id` pinned.
    pub(crate) fn song_pinned(&self, id: &str) -> bool {
        self.pinned_songs.contains(id)
    }

    /// Reads the song pins of the account, after the playlists were loaded.
    pub(crate) fn load_song_pins(&self) -> Task<Message> {
        let catalog = self.services.catalog.clone_refs();
        Task::perform(
            async move { catalog.pinned_library_songs().await.ok() },
            |pins| match pins {
                Some(pins) => Message::TrackMenu(TrackMenuMessage::PinsLoaded(pins)),
                None => Message::DismissStatus,
            },
        )
    }

    pub(crate) fn update_track_menu(&mut self, message: TrackMenuMessage) -> Task<Message> {
        match message {
            TrackMenuMessage::Pin { id, pin } => {
                // The change shows at once; Apple's refusal puts it back.
                if pin {
                    self.pinned_songs.insert(id.clone());
                } else {
                    self.pinned_songs.remove(&id);
                }
                let catalog = self.services.catalog.clone_refs();
                let sent = id.clone();
                return Task::perform(
                    async move {
                        catalog
                            .pin_library_song(&sent, pin)
                            .await
                            .map_err(|e| e.to_string())
                    },
                    move |result| Message::TrackMenu(TrackMenuMessage::Pinned { id, pin, result }),
                );
            }
            TrackMenuMessage::Pinned { id, pin, result } => match result {
                Ok(()) => {
                    let text = if pin { "Brano pinnato" } else { "Pin rimosso" };
                    self.notify(Icon::Pin, text);
                }
                Err(error) => {
                    if pin {
                        self.pinned_songs.remove(&id);
                    } else {
                        self.pinned_songs.insert(id);
                    }
                    self.error = Some(format!("Pin del brano non riuscito: {error}"));
                }
            },
            TrackMenuMessage::PinsLoaded(pins) => {
                self.pinned_songs = pins.into_iter().collect();
            }
            TrackMenuMessage::SuggestLess(track) => {
                let catalog = self.services.catalog.clone_refs();
                let id = track.id.0.clone();
                let title = track.title.clone();
                return Task::perform(
                    async move { catalog.suggest_less(&id).await.map_err(|e| e.to_string()) },
                    move |result| {
                        Message::TrackMenu(TrackMenuMessage::SuggestedLess { title, result })
                    },
                );
            }
            TrackMenuMessage::SuggestedLess { title, result } => match result {
                Ok(()) => self.notify(
                    Icon::Check,
                    format!("Te ne suggeriremo meno come «{title}»"),
                ),
                Err(error) => self.error = Some(format!("Suggerisci meno non riuscito: {error}")),
            },
            TrackMenuMessage::AddRandomToAccount { playlist, track } => {
                self.playlist_edit_generation += 1;
                self.playlist_edit_pending += 1;
                let catalog = self.services.catalog.clone_refs();
                let slot = random_slot();
                return Task::perform(
                    async move {
                        catalog
                            .add_track_to_apple_playlist_random(&playlist, &track, slot)
                            .await
                            .map(|()| format!("Aggiunto alla playlist: {}", track.title))
                            .map_err(|e| e.to_string())
                    },
                    |result| Message::TrackMenu(TrackMenuMessage::AddedRandom(result)),
                );
            }
            TrackMenuMessage::AddedRandom(result) => {
                self.playlist_edit_pending = self.playlist_edit_pending.saturating_sub(1);
                match result {
                    Ok(status) => {
                        self.status = Some(status.clone());
                        self.notify(Icon::Check, status);
                    }
                    Err(error) => self.error = Some(error),
                }
            }
            TrackMenuMessage::Properties(track) => {
                let db = self.services.catalog.db().clone();
                let row = am_catalog::local_row(&track.id.0);
                let catalog = self.services.catalog.clone_refs();
                return Task::perform(
                    async move {
                        let id = track.id.0.clone();
                        let props = db
                            .track_props(&id)
                            .await
                            .ok()
                            .flatten()
                            .and_then(|json| serde_json::from_str(&json).ok())
                            .unwrap_or_default();
                        let (plays, last_play) = db.play_stats(&id).await.unwrap_or((0, None));
                        let local = match row {
                            Some(row) => local_facts(&catalog, row).await,
                            None => None,
                        };
                        Box::new(PropertiesData {
                            track: *track,
                            props,
                            plays,
                            last_play,
                            local,
                        })
                    },
                    |data| Message::TrackMenu(TrackMenuMessage::PropertiesLoaded(data)),
                );
            }
            TrackMenuMessage::PropertiesLoaded(data) => {
                self.properties_loaded = Some(*data);
            }
            TrackMenuMessage::SaveProperties { track_id, props } => {
                let db = self.services.catalog.db().clone();
                let reload = self.now.as_ref().is_some_and(|now| now.id.0 == track_id);
                let lyrics = reload.then(|| Message::LoadLyrics(track_id.clone()));
                let save = Task::perform(
                    async move {
                        let json = serde_json::to_string(&*props).map_err(|e| e.to_string())?;
                        db.set_track_props(&track_id, &json)
                            .await
                            .map_err(|e| e.to_string())?;
                        Ok("Proprietà salvate su questo computer".to_string())
                    },
                    |result| Message::TrackMenu(TrackMenuMessage::PropertiesSaved(result)),
                );
                // The song playing takes its new lyrics at once.
                return match lyrics {
                    Some(lyrics) => Task::batch([save, Task::done(lyrics)]),
                    None => save,
                };
            }
            TrackMenuMessage::PropertiesSaved(result) => match result {
                Ok(text) => self.notify(Icon::Check, text),
                Err(error) => self.error = Some(error),
            },
        }
        Task::none()
    }
}

async fn local_facts(catalog: &am_catalog::Catalog, row: i64) -> Option<LocalFacts> {
    let db = catalog.db();
    let track = db
        .list_local_tracks()
        .await
        .ok()?
        .into_iter()
        .find(|t| t.id == row)?;
    let custom = db.custom_info(&track.path).await.ok().flatten();
    Some(LocalFacts {
        size_bytes: track.size_bytes,
        album_artist: track.album_artist,
        genre: track.genre,
        year: track.year,
        composer: custom.as_ref().and_then(|c| c.composer.clone()),
        comment: custom.and_then(|c| c.comment),
        path: track.path,
    })
}

/// A number that changes from one call to the next, to pick a random place.
fn random_slot() -> usize {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos() as usize);
    nanos ^ (nanos >> 7)
}

/// Lyrics typed by hand have no timing: the lines are spread over the song, so
/// the page still follows the music roughly.
pub(crate) fn plain_lyrics(text: &str, duration_ms: u64) -> Vec<am_applemusic::lyrics::LyricLine> {
    let lines: Vec<&str> = text.lines().collect();
    let step = if duration_ms > 0 && !lines.is_empty() {
        duration_ms as f64 / 1000.0 / lines.len() as f64
    } else {
        4.0
    };
    lines
        .into_iter()
        .enumerate()
        .map(|(index, line)| am_applemusic::lyrics::LyricLine {
            begin: index as f64 * step,
            end: Some((index + 1) as f64 * step),
            text: line.to_string(),
            ..Default::default()
        })
        .collect()
}
