//! Watching the videos of songs and albums. The window plays them (see
//! `glass/video.rs`); here is what it plays and what happens to the music.

use am_applemusic::home::HomeItem;
use am_applemusic::link::{AppleLink, Video};
use am_core::Track;
use am_output::OpenMode;

use crate::lang::tr;
use crate::{App, Message, Task};

#[derive(Debug, Clone)]
pub enum VideoMsg {
    Open(Video),
    /// Looks for the video of a song and opens it.
    OfSong(Box<Track>),
    Found {
        song: String,
        result: Result<Option<HomeItem>, String>,
    },
    OfAlbum {
        album: String,
        videos: Vec<HomeItem>,
    },
    /// What the player says of the video it has opened.
    Named {
        title: String,
        artist: String,
    },
    Close,
    /// This computer has nothing to show them with.
    Unavailable,
}

#[derive(Debug, Default)]
pub struct VideoState {
    /// The one on screen.
    pub(crate) open: Option<Video>,
    pub(crate) title: String,
    pub(crate) artist: String,
    /// Asked for with the space bar, the keys of the keyboard or the taskbar.
    pub(crate) toggles: u32,
    looking_for: Option<String>,
    /// The videos of the album on screen.
    pub(crate) album: Option<(String, Vec<HomeItem>)>,
    /// The output was left to the video: the music had it all for itself.
    lent_output: bool,
}

pub(crate) fn of_item(item: &HomeItem) -> Option<Video> {
    match AppleLink::parse(&item.id)? {
        AppleLink::Video(video) => Some(video),
        _ => None,
    }
}

impl App {
    /// The video in front of everything else.
    pub fn open_video_id(&self) -> Option<&str> {
        self.video.open.as_ref().map(|video| video.id.as_str())
    }

    pub(crate) fn update_video(&mut self, message: VideoMsg) -> Task<Message> {
        match message {
            VideoMsg::Open(video) => {
                self.cancel_restore();
                self.services.engine.pause();
                if self.exclusive && !self.video.lent_output {
                    self.video.lent_output = true;
                    self.lend_output(OpenMode::Shared);
                }
                self.video.looking_for = None;
                self.video.title.clear();
                self.video.artist.clear();
                self.video.open = Some(video);
            }
            VideoMsg::OfSong(track) => {
                let song = track.id.0.clone();
                self.video.looking_for = Some(song.clone());
                self.status = Some(tr("Cerco il video…").into());
                let catalog = self.services.catalog.clone_refs();
                return Task::perform(
                    async move { catalog.song_video(&track).await.map_err(|e| e.to_string()) },
                    move |result| Message::Video(VideoMsg::Found { song, result }),
                );
            }
            VideoMsg::Found { song, result } => {
                if self.video.looking_for.as_ref() != Some(&song) {
                    return Task::none();
                }
                self.video.looking_for = None;
                self.status = None;
                match result {
                    Ok(Some(item)) => {
                        if let Some(video) = of_item(&item) {
                            return self.update_video(VideoMsg::Open(video));
                        }
                    }
                    Ok(None) => {
                        self.error = Some(tr("Questa canzone non ha un video.").into());
                    }
                    Err(error) => self.error = Some(error),
                }
            }
            VideoMsg::OfAlbum { album, videos } => self.video.album = Some((album, videos)),
            VideoMsg::Named { title, artist } => {
                self.video.title = title;
                self.video.artist = artist;
            }
            VideoMsg::Unavailable => {
                let closed = self.update_video(VideoMsg::Close);
                self.error = Some(
                    tr("Per vedere i video serve WebView2 di Microsoft, che manca su questo PC.")
                        .into(),
                );
                return closed;
            }
            VideoMsg::Close => {
                self.video.open = None;
                if std::mem::take(&mut self.video.lent_output) && self.exclusive {
                    self.lend_output(OpenMode::Exclusive);
                }
            }
        }
        Task::none()
    }

    fn lend_output(&self, mode: OpenMode) {
        let device = self.services.config.lock().audio.device.clone();
        self.services.engine.reconfigure(mode, device);
    }

    pub(crate) fn load_album_videos(&self, id: &str) -> Task<Message> {
        // Only the catalog knows them.
        if id.is_empty() || !id.bytes().all(|byte| byte.is_ascii_digit()) {
            return Task::none();
        }
        let catalog = self.services.catalog.clone_refs();
        let (asked, album) = (id.to_string(), id.to_string());
        Task::perform(
            async move { catalog.album_videos(&asked).await },
            move |result| {
                let videos = result.unwrap_or_else(|error| {
                    tracing::warn!(%error, "videos of the album unavailable");
                    Vec::new()
                });
                Message::Video(VideoMsg::OfAlbum { album, videos })
            },
        )
    }

    pub(crate) fn album_videos(&self, id: &str) -> &[HomeItem] {
        match &self.video.album {
            Some((album, videos)) if album == id => videos,
            _ => &[],
        }
    }
}
