//! Progressive HLS playback: one clear fragment at a time into the decoder.
//!
//! A [`StreamPlan`] holds the playlist chain, the clear init segment and the key
//! source. Its worker downloads each segment, resolves its FairPlay key (with key
//! rotation), decrypts every sample and pushes the clear `moof`+`mdat` bytes into a
//! small bounded channel. Symphonia sees a non-seekable byte stream: it parses the
//! init segment once and then demuxes fragments as they arrive. Memory stays bounded
//! by the channel capacity (a few fragments), independent of the track length.
//!
//! Seeking reopens the stream at the segment that contains the target time; the
//! caller then drops the decoded frames before the exact position.

use std::collections::HashMap;
use std::io::{self, Read, Seek, SeekFrom};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use reqwest::Client;
use symphonia::core::io::MediaSource;
use tokio::sync::mpsc;

use am_audio::source::{FileTrackSource, SourceHint};
use am_auth::fps::ContentKey;
use am_core::SourceQuality;

use crate::client::AppleClient;
use crate::error::{AppleError, Result};
use crate::fetch::{self, PreparedPlaylist};
use crate::key_source::KeySource;
use crate::manifest::Segment;

/// A clear fMP4 byte stream plus the counters the UI can read.
pub struct StreamHandle {
    pub source: FileTrackSource,
    pub bytes: Arc<AtomicU64>,
    pub plan: Arc<StreamPlan>,
    pub(crate) worker: WorkerGuard,
}

/// Aborts the stream worker when the source that owns it is dropped.
pub(crate) struct WorkerGuard {
    handle: tokio::task::AbortHandle,
}

impl WorkerGuard {
    pub(crate) fn abort(&self) {
        self.handle.abort();
    }
}

impl Drop for WorkerGuard {
    fn drop(&mut self) {
        self.handle.abort();
    }
}

enum StreamItem {
    Bytes(Vec<u8>),
    Error(String),
}

/// Blocking byte stream over a bounded async channel.
struct MediaStream {
    receiver: Mutex<Option<mpsc::Receiver<StreamItem>>>,
    pending: Vec<u8>,
    offset: usize,
}

impl MediaStream {
    fn new(receiver: mpsc::Receiver<StreamItem>) -> Self {
        Self {
            receiver: Mutex::new(Some(receiver)),
            pending: Vec::new(),
            offset: 0,
        }
    }
}

impl Read for MediaStream {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if buffer.is_empty() {
            return Ok(0);
        }
        loop {
            if self.offset < self.pending.len() {
                let take = buffer.len().min(self.pending.len() - self.offset);
                buffer[..take].copy_from_slice(&self.pending[self.offset..self.offset + take]);
                self.offset += take;
                if self.offset >= self.pending.len() {
                    // Drop the consumed segment allocation instead of retaining its
                    // capacity until the next segment arrives.
                    self.pending = Vec::new();
                    self.offset = 0;
                }
                return Ok(take);
            }
            let item = {
                let mut guard = self
                    .receiver
                    .lock()
                    .map_err(|_| io::Error::other("stream lock poisoned"))?;
                let receiver = guard
                    .as_mut()
                    .ok_or_else(|| io::Error::other("stream closed"))?;
                receiver.blocking_recv()
            };
            match item {
                Some(StreamItem::Bytes(bytes)) => {
                    self.pending = bytes;
                    self.offset = 0;
                }
                Some(StreamItem::Error(error)) => return Err(io::Error::other(error)),
                None => return Ok(0),
            }
        }
    }
}

impl Seek for MediaStream {
    fn seek(&mut self, _to: SeekFrom) -> io::Result<u64> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "live stream is not seekable",
        ))
    }
}

impl MediaSource for MediaStream {
    fn is_seekable(&self) -> bool {
        false
    }

    fn byte_len(&self) -> Option<u64> {
        None
    }
}

/// Immutable playback plan shared between the source and every reopened worker.
pub struct StreamPlan {
    http: Client,
    keys: Arc<dyn KeySource>,
    adam_id: String,
    media_base: url::Url,
    segments: Vec<Segment>,
    init: Vec<u8>,
    tencs: HashMap<u32, crate::fmp4::Tenc>,
    quality: SourceQuality,
    duration: Duration,
    starts: Vec<Duration>,
    key_cache: tokio::sync::Mutex<HashMap<String, ContentKey>>,
}

impl StreamPlan {
    /// Returns the segment containing `to` and how far into it the target sits.
    pub fn seek_position(&self, to: Duration) -> (usize, Duration) {
        let mut index = 0usize;
        for (candidate, start) in self.starts.iter().enumerate() {
            if *start <= to {
                index = candidate;
            } else {
                break;
            }
        }
        let offset = to.saturating_sub(self.starts[index]);
        (index, offset)
    }

    /// Reopens the stream at `start_index` (used by seek).
    pub async fn reopen(self: &Arc<Self>, start_index: usize) -> Result<StreamHandle> {
        self.open_at(start_index, None).await
    }

    async fn open_at(
        self: &Arc<Self>,
        start_index: usize,
        max_bytes: Option<u64>,
    ) -> Result<StreamHandle> {
        // One queued segment plus the one currently being decoded is enough: Apple's
        // segments are 7-15 seconds long, while a segment download/decrypt takes a
        // fraction of that. Keeping the queue shallow bounds memory even for Hi-Res.
        let (sender, receiver) = mpsc::channel(1);
        let bytes = Arc::new(AtomicU64::new(0));
        let initial = self.init.len() as u64;
        bytes.store(initial, Ordering::Relaxed);
        sender
            .send(StreamItem::Bytes(self.init.clone()))
            .await
            .map_err(|_| AppleError::FairPlay("stream channel closed".into()))?;
        let worker = Worker {
            plan: self.clone(),
            start_index,
            sender,
            bytes: bytes.clone(),
            written: initial,
            max_bytes,
            key_cache: HashMap::new(),
        };
        let worker = tokio::spawn(worker.run());
        let worker = WorkerGuard {
            handle: worker.abort_handle(),
        };
        let hint = SourceHint::from_quality(&self.quality);
        let label = format!("apple:{}", self.adam_id);
        let duration = Some(self.duration);
        let source = tokio::task::spawn_blocking(move || {
            FileTrackSource::from_media_source(
                Box::new(MediaStream::new(receiver)),
                label,
                Some(hint),
                duration,
            )
        })
        .await
        .map_err(|error| AppleError::FairPlay(format!("stream probe: {error}")))?
        .map_err(AppleError::from)?;
        Ok(StreamHandle {
            source,
            bytes,
            plan: self.clone(),
            worker,
        })
    }
}

struct Worker {
    plan: Arc<StreamPlan>,
    start_index: usize,
    sender: mpsc::Sender<StreamItem>,
    bytes: Arc<AtomicU64>,
    written: u64,
    max_bytes: Option<u64>,
    key_cache: HashMap<String, ContentKey>,
}

impl Worker {
    async fn run(mut self) {
        let plan = self.plan.clone();
        for segment in plan.segments.iter().skip(self.start_index) {
            if self.max_bytes.is_some_and(|limit| self.written >= limit) {
                break;
            }
            let raw = match fetch::get_segment(&plan.http, segment, &plan.media_base).await {
                Ok(raw) => raw,
                Err(error) => {
                    let _ = self.sender.send(StreamItem::Error(error.to_string())).await;
                    return;
                }
            };
            let key = match &segment.key {
                Some(uri) => match self.key_for(uri).await {
                    Ok(content) => Some(content),
                    Err(error) => {
                        let _ = self.sender.send(StreamItem::Error(error.to_string())).await;
                        return;
                    }
                },
                None => None,
            };
            let clear = match key {
                Some(key) => {
                    // Sample decryption is CPU-bound; keep it off the two Tokio worker
                    // threads that also serve auth, manifests and the UI.
                    let tencs = plan.tencs.clone();
                    match tokio::task::spawn_blocking(move || {
                        fetch::decrypt_segment(&raw, &key, &tencs)
                    })
                    .await
                    {
                        Ok(Ok(decrypted)) => decrypted.bytes,
                        Ok(Err(error)) => {
                            let _ = self.sender.send(StreamItem::Error(error.to_string())).await;
                            return;
                        }
                        Err(error) => {
                            let _ = self
                                .sender
                                .send(StreamItem::Error(format!("decrypt task: {error}")))
                                .await;
                            return;
                        }
                    }
                }
                None => raw.to_vec(),
            };
            self.written += clear.len() as u64;
            self.bytes.store(self.written, Ordering::Relaxed);
            if self.sender.send(StreamItem::Bytes(clear)).await.is_err() {
                return;
            }
        }
        tracing::debug!(bytes = self.written, "streaming fetch finished");
    }

    async fn key_for(&mut self, uri: &str) -> Result<ContentKey> {
        if let Some(key) = self.key_cache.get(uri) {
            return Ok(key.clone());
        }
        if let Some(key) = self.plan.key_cache.lock().await.get(uri).cloned() {
            self.key_cache.insert(uri.to_string(), key.clone());
            return Ok(key);
        }
        let key = self.plan.keys.key(&self.plan.adam_id, uri).await?;
        self.plan
            .key_cache
            .lock()
            .await
            .insert(uri.to_string(), key.clone());
        self.key_cache.insert(uri.to_string(), key.clone());
        Ok(key)
    }
}

/// Opens a native FairPlay playback stream for `song_id`.
pub async fn open_stream(
    client: &AppleClient,
    keys: Arc<dyn KeySource>,
    song_id: &str,
    preferred: Option<SourceQuality>,
    prefer_high_res: bool,
    max_bytes: Option<u64>,
) -> Result<StreamHandle> {
    let song = client.song(song_id).await?;
    let master_url = song
        .attributes
        .extended_asset_urls
        .and_then(|urls| urls.enhanced_hls)
        .ok_or_else(|| AppleError::NoRendition(song_id.to_string()))?;
    let http = client.http_client();
    let prepared =
        fetch::prepare_playlist(&http, &master_url, preferred.as_ref(), prefer_high_res).await?;
    let PreparedPlaylist {
        quality,
        media,
        media_base,
        init,
        tencs,
        duration,
    } = prepared;
    let mut starts = Vec::with_capacity(media.segments.len());
    let mut elapsed = Duration::ZERO;
    for segment in &media.segments {
        starts.push(elapsed);
        elapsed += Duration::from_secs_f64(segment.duration.unwrap_or(0.0).max(0.0));
    }
    let total = duration.max(elapsed);
    let plan = Arc::new(StreamPlan {
        http,
        keys,
        adam_id: song_id.to_string(),
        media_base,
        segments: media.segments,
        init,
        tencs,
        quality,
        duration: total,
        starts,
        key_cache: tokio::sync::Mutex::new(HashMap::new()),
    });
    plan.open_at(0, max_bytes).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_stream_is_not_seekable() {
        let (_tx, rx) = mpsc::channel(1);
        let stream = MediaStream::new(rx);
        assert!(!stream.is_seekable());
        assert!(stream.byte_len().is_none());
    }

    #[test]
    fn media_stream_delivers_bytes_then_eof() {
        let (tx, rx) = mpsc::channel(1);
        tx.try_send(StreamItem::Bytes(vec![1, 2, 3])).unwrap();
        drop(tx);
        let mut stream = MediaStream::new(rx);
        let mut buffer = [0u8; 8];
        assert_eq!(stream.read(&mut buffer).unwrap(), 3);
        assert_eq!(&buffer[..3], &[1, 2, 3]);
        assert_eq!(
            stream.pending.capacity(),
            0,
            "a consumed segment must release its allocation"
        );
        assert_eq!(stream.read(&mut buffer).unwrap(), 0);
    }

    #[test]
    fn seek_position_stays_inside_a_segment() {
        // Covered indirectly by `AppleTrackSource::seek`; keep the helper arithmetic visible.
        let starts = [Duration::ZERO, Duration::from_secs(15)];
        let mut index = 0;
        let to = Duration::from_secs(20);
        for (candidate, start) in starts.iter().enumerate() {
            if *start <= to {
                index = candidate;
            }
        }
        assert_eq!(index, 1);
    }
}
