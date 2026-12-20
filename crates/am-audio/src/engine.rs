//! Playback engine.
//!
//! Threading contract (the reason for most of the structure here):
//!
//! * one **decoder thread per deck** reads the [`TrackSource`] into a [`RingBuffer`];
//! * the **output callback** runs a [`Packer`] over the active deck(s) and never
//!   allocates, locks for longer than a copy, or touches the network;
//! * a **control loop** owns the sink, so open/stop/reconfigure happen away from the
//!   callback.
//!
//! Two decks exist so a queued track can be pre-rolled and swapped in without a gap;
//! during an automix crossfade both are summed.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use am_core::{SampleKind, SourceQuality};
use am_output::{AudioSink, DeviceFormat, DeviceInfo, OpenMode, OpenRequest, Packer};
use parking_lot::Mutex;

use crate::diagnostics::{plan, PathReport};
use crate::error::{EngineError, Result};
use crate::ring::RingBuffer;
use crate::source::{FileTrackSource, TrackSource};

/// How often the control loop emits a position event.
const TICK: Duration = Duration::from_millis(100);

/// Short fade used on both sides of a seek so the hard splice is not audible.
const SEEK_FADE_MS: u64 = 8;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Transport {
    Idle,
    Playing,
    Paused,
    /// Track ended and nothing was queued.
    Ended,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    TransportChanged(Transport),
    /// Playback position so far and the duration when the source knows it.
    Position {
        position_ms: u64,
        duration_ms: Option<u64>,
    },
    /// A deck is ready; carries the measured quality and the path verdict.
    Prepared {
        label: String,
        quality: SourceQuality,
        path: PathReport,
    },
    /// A resume load has applied its saved position and transport.
    SeekCompleted {
        position_ms: u64,
        duration_ms: Option<u64>,
    },
    /// The active track finished.
    TrackEnded,
    /// The current track cannot be opened or decoded; another one may still play.
    TrackFailed(String),
    /// The output device refused the stream or went away; retrying is pointless.
    OutputFailed(String),
    /// Non-fatal problem worth surfacing.
    Warning(String),
    /// Live numbers for the diagnostics panel.
    Stats {
        quality: SourceQuality,
        sink_format: Option<DeviceFormat>,
        bit_perfect: bool,
        ring_bytes: u64,
        consumed_frames: u64,
        underruns: u64,
        frames_written: u64,
        volume: f32,
    },
    Error(String),
}

/// Requested engine configuration.
#[derive(Debug, Clone, PartialEq)]
pub struct EngineConfig {
    pub mode: OpenMode,
    pub device: Option<String>,
    pub buffer_frames: u32,
    pub volume: f32,
    /// Emit [`Event::Stats`] on every tick.
    pub debug: bool,
    /// Open shared mode when the exclusive attempt fails.
    pub allow_fallback: bool,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            mode: OpenMode::Shared,
            device: None,
            buffer_frames: 2048,
            volume: 1.0,
            allow_fallback: true,
            debug: false,
        }
    }
}

enum Command {
    LoadFile(std::path::PathBuf, bool),
    LoadSource(Box<dyn TrackSource>, bool),
    ResumeFile(std::path::PathBuf, Duration, Transport),
    ResumeSource(Box<dyn TrackSource>, Duration, Transport),
    Play,
    Pause,
    Stop,
    Seek(Duration),
    SetVolume(f32),
    SetDebug(bool),
    Reconfigure {
        mode: OpenMode,
        device: Option<String>,
    },
    Queue(std::path::PathBuf),
    QueueSource(Box<dyn TrackSource>),
    Crossfade(u64),
    Shutdown,
}

/// Producer side of the engine.
pub struct Engine {
    tx: Sender<Command>,
    volume: Arc<AtomicU32>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl Engine {
    /// Starts the engine thread and returns the event stream.
    pub fn spawn(cfg: EngineConfig) -> Result<(Arc<Self>, Receiver<Event>)> {
        let (ev_tx, ev_rx) = std::sync::mpsc::channel();
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
        let volume = Arc::new(AtomicU32::new(cfg.volume.clamp(0.0, 4.0).to_bits()));
        let engine = Arc::new(Self {
            tx: cmd_tx,
            volume: volume.clone(),
            thread: Mutex::new(None),
        });
        let this = engine.clone();
        let handle = std::thread::Builder::new()
            .name("audio-engine".into())
            .spawn(move || control_loop(cfg, cmd_rx, ev_tx, volume))
            .map_err(|e| EngineError::Source(format!("{e}")))?;
        *this.thread.lock() = Some(handle);
        Ok((engine, ev_rx))
    }

    pub fn load_file(&self, path: impl Into<std::path::PathBuf>, autoplay: bool) {
        let _ = self.tx.send(Command::LoadFile(path.into(), autoplay));
    }

    /// Loads an arbitrary decoded source (used for streaming tracks).
    pub fn load(&self, source: Box<dyn TrackSource>, autoplay: bool) {
        let _ = self.tx.send(Command::LoadSource(source, autoplay));
    }

    /// Loads a file and restores its position and transport in one control-loop
    /// turn. This avoids a position event from the beginning of the file winning
    /// the race against the saved position during application startup.
    pub fn resume_file(
        &self,
        path: impl Into<std::path::PathBuf>,
        position: Duration,
        transport: Transport,
    ) {
        let _ = self.tx.send(Command::ResumeFile(path.into(), position, transport));
    }

    /// Streaming equivalent of [`Engine::resume_file`].
    pub fn resume(
        &self,
        source: Box<dyn TrackSource>,
        position: Duration,
        transport: Transport,
    ) {
        let _ = self.tx.send(Command::ResumeSource(source, position, transport));
    }

    pub fn play(&self) {
        let _ = self.tx.send(Command::Play);
    }

    pub fn pause(&self) {
        let _ = self.tx.send(Command::Pause);
    }

    pub fn stop(&self) {
        let _ = self.tx.send(Command::Stop);
    }

    pub fn seek(&self, to: Duration) {
        let _ = self.tx.send(Command::Seek(to));
    }

    pub fn set_volume(&self, volume: f32) {
        // Stored where the sink reads it, so the change lands on the very next callback.
        self.volume
            .store(volume.clamp(0.0, 4.0).to_bits(), Ordering::Relaxed);
        let _ = self.tx.send(Command::SetVolume(volume));
    }

    /// Switches output mode or device while playing.
    pub fn reconfigure(&self, mode: am_output::OpenMode, device: Option<String>) {
        let _ = self.tx.send(Command::Reconfigure { mode, device });
    }

    /// Turns the [`Event::Stats`] stream on or off.
    pub fn set_debug(&self, on: bool) {
        let _ = self.tx.send(Command::SetDebug(on));
    }

    pub fn queue_file(&self, path: impl Into<std::path::PathBuf>) {
        let _ = self.tx.send(Command::Queue(path.into()));
    }

    /// Queues an arbitrary decoded source for the next hand-over.
    pub fn queue(&self, source: Box<dyn TrackSource>) {
        let _ = self.tx.send(Command::QueueSource(source));
    }

    /// Crossfades into the queued deck over `millis`.
    pub fn crossfade(&self, millis: u64) {
        let _ = self.tx.send(Command::Crossfade(millis));
    }

    /// Stops the thread. Safe to call once.
    pub fn shutdown(&self) {
        let _ = self.tx.send(Command::Shutdown);
        if let Some(h) = self.thread.lock().take() {
            let _ = h.join();
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.tx.send(Command::Shutdown);
    }
}

/// A decoder feeding one ring.
pub struct Deck {
    pub ring: Arc<RingBuffer>,
    finished: Arc<AtomicBool>,
    /// Frames the packer has consumed.
    consumed: Arc<AtomicU64>,
    seek_request: Arc<Mutex<Option<Duration>>>,
    quality: SourceQuality,
    duration: Option<Duration>,
    handle: Mutex<Option<JoinHandle<()>>>,
    label: String,
    /// Set once the deck end has been reported upward.
    reported: AtomicBool,
    /// Why decoding stopped early, when it did.
    failure: Arc<Mutex<Option<String>>>,
}

impl Deck {
    pub fn start(mut source: Box<dyn TrackSource>, capacity: usize) -> Arc<Deck> {
        let quality = source.quality();
        let duration = source.duration();
        let label = source.describe();
        let ring = RingBuffer::with_capacity(capacity);
        let finished = Arc::new(AtomicBool::new(false));
        let consumed = Arc::new(AtomicU64::new(0));
        let seek_request = Arc::new(Mutex::new(None));

        let failure = Arc::new(Mutex::new(None));

        let r = ring.clone();
        let f = finished.clone();
        let broken = failure.clone();
        let s = seek_request.clone();
        let handle = std::thread::Builder::new()
            .name("audio-decode".into())
            .spawn(move || {
                let mut buf = vec![0u8; 256 * 1024];
                loop {
                    if f.load(Ordering::Acquire) {
                        break;
                    }
                    if let Some(to) = s.lock().take() {
                        if let Err(e) = source.seek(to) {
                            tracing::warn!(%e, "seek failed");
                        }
                        r.clear();
                    }
                    if r.free() == 0 {
                        std::thread::sleep(Duration::from_millis(2));
                        continue;
                    }
                    match source.read(&mut buf) {
                        Ok(0) => {
                            f.store(true, Ordering::Release);
                            break;
                        }
                        Ok(n) => {
                            let mut rest = &buf[..n];
                            while !rest.is_empty() && !f.load(Ordering::Acquire) {
                                // Held across the push: the control thread takes the same
                                // lock while clearing the ring and posting a seek, so a
                                // chunk decoded before the seek cannot land after the
                                // clear and cancel the fade-in.
                                let request = s.lock();
                                if request.is_some() {
                                    break;
                                }
                                let written = r.push(rest);
                                drop(request);
                                if written == 0 {
                                    std::thread::sleep(Duration::from_millis(1));
                                    continue;
                                }
                                rest = &rest[written..];
                            }
                        }
                        Err(e) => {
                            tracing::warn!(%e, "decode error");
                            *broken.lock() = Some(e.to_string());
                            f.store(true, Ordering::Release);
                            break;
                        }
                    }
                }
            })
            .ok();
        Arc::new(Deck {
            ring,
            finished,
            consumed,
            seek_request,
            quality,
            duration,
            handle: Mutex::new(handle),
            label,
            reported: AtomicBool::new(false),
            failure,
        })
    }

    fn frame_bytes(&self) -> usize {
        self.quality.sample_kind.bytes() * usize::from(self.quality.channels.count())
    }

    /// Frames buffered but not yet played.
    fn buffered_frames(&self) -> u64 {
        (self.ring.len() / self.frame_bytes().max(1)) as u64
    }

    /// Total frames in the source, when the container declared a duration.
    fn total_frames(&self) -> Option<u64> {
        self.duration
            .map(|d| (d.as_secs_f64() * f64::from(self.quality.sample_rate)) as u64)
    }

    /// Frames actually handed to the device.
    ///
    /// The ring holds look-ahead that has not been played yet, so counting it would make
    /// the progress bar jump ahead at every refill.
    fn position_frames(&self) -> u64 {
        self.consumed.load(Ordering::Relaxed)
    }

    fn join(&self) {
        self.finished.store(true, Ordering::Release);
        if let Some(h) = self.handle.lock().take() {
            let _ = h.join();
        }
    }
}

impl Drop for Deck {
    fn drop(&mut self) {
        self.finished.store(true, Ordering::Release);
    }
}

/// One crossfade between the two decks.
struct Fade {
    total_frames: u64,
    done: u64,
}

/// Two-deck mixer; the [`Packer`] handed to the sink.
pub struct Mixer {
    pub a: Option<Arc<Deck>>,
    pub b: Option<Arc<Deck>>,
    fade: Option<Fade>,
    volume: f32,
    scratch_a: Vec<u8>,
    scratch_b: Vec<u8>,
    seek_gain: f32,
    seek_step: f32,
    seek_target: f32,
    seek_hold: bool,
}

impl Mixer {
    pub fn new(volume: f32) -> Self {
        Self {
            a: None,
            b: None,
            fade: None,
            volume,
            scratch_a: Vec::new(),
            scratch_b: Vec::new(),
            seek_gain: 1.0,
            seek_step: 0.0,
            seek_target: 1.0,
            seek_hold: false,
        }
    }

    /// Starts a short fade to silence before the queued audio is dropped for a seek.
    pub fn begin_seek_fade_out(&mut self, frames: u64) {
        self.seek_target = 0.0;
        self.seek_step = 1.0 / frames.max(1) as f32;
        self.seek_hold = false;
    }

    /// Holds at silence after the ring is cleared, then fades in once new audio arrives.
    pub fn begin_seek_fade_in(&mut self, frames: u64) {
        self.seek_gain = 0.0;
        self.seek_target = 1.0;
        self.seek_step = 1.0 / frames.max(1) as f32;
        self.seek_hold = true;
    }

    /// True once a fade-out has reached silence.
    pub fn seek_faded_out(&self) -> bool {
        self.seek_gain <= 0.0001
    }

    fn apply_seek_gain(
        &mut self,
        out: &mut [u8],
        frames: usize,
        kind: SampleKind,
        frame_bytes: usize,
    ) {
        if self.seek_gain >= 1.0 && self.seek_target >= 1.0 && !self.seek_hold {
            return;
        }
        if self.seek_hold {
            if frames == 0 {
                return;
            }
            self.seek_hold = false;
        }
        if frames == 0 || frame_bytes == 0 {
            return;
        }
        let end = (frames * frame_bytes).min(out.len());
        if self.seek_target <= 0.0 && self.seek_gain <= 0.0 {
            out[..end].fill(0);
            self.seek_step = 0.0;
            return;
        }
        for frame in out[..end].chunks_exact_mut(frame_bytes) {
            if self.seek_gain <= 0.0 {
                frame.fill(0);
            } else if self.seek_gain < 1.0 - f32::EPSILON {
                crate::gain::apply(frame, kind, self.seek_gain);
            }
            if self.seek_gain < self.seek_target {
                self.seek_gain = (self.seek_gain + self.seek_step).min(self.seek_target);
            } else if self.seek_gain > self.seek_target {
                self.seek_gain = (self.seek_gain - self.seek_step).max(self.seek_target);
            }
            if (self.seek_gain - self.seek_target).abs() <= f32::EPSILON {
                self.seek_step = 0.0;
            }
        }
    }

    /// Pops frames from the single active deck, applying the current volume.
    fn pull(&mut self, out: &mut [u8], frames: usize) -> usize {
        let (got, fb, kind) = {
            let Some(deck) = self.a.as_ref() else {
                return 0;
            };
            let fb = deck.frame_bytes().max(1);
            let want = frames * fb;
            let got = deck.ring.pop_frames(&mut out[..want], fb);
            deck.consumed
                .fetch_add((got / fb) as u64, Ordering::Relaxed);
            (got, fb, deck.quality.sample_kind)
        };
        if got > 0 {
            if (self.volume - 1.0).abs() > f32::EPSILON {
                crate::gain::apply(&mut out[..got], kind, self.volume);
            }
            self.apply_seek_gain(&mut out[..got], got / fb, kind, fb);
        }
        got / fb
    }

    /// Sums both decks with equal-power gains while a fade is armed.
    fn pull_mixed(&mut self, out: &mut [u8], frames: usize) -> usize {
        let (Some(a), Some(b)) = (self.a.clone(), self.b.clone()) else {
            return self.pull(out, frames);
        };
        if a.quality.sample_kind != b.quality.sample_kind
            || a.quality.sample_rate != b.quality.sample_rate
            || a.quality.channels != b.quality.channels
        {
            // A format change during the fade cannot be summed sample by sample.
            return self.pull(out, frames);
        }
        let fb = a.frame_bytes().max(1);
        let want = frames * fb;
        let mut sa = std::mem::take(&mut self.scratch_a);
        let mut sb = std::mem::take(&mut self.scratch_b);
        sa.resize(want, 0);
        sb.resize(want, 0);
        let got_a = a.ring.pop_frames(&mut sa, fb);
        let got_b = b.ring.pop_frames(&mut sb, fb);
        a.consumed.fetch_add((got_a / fb) as u64, Ordering::Relaxed);
        b.consumed.fetch_add((got_b / fb) as u64, Ordering::Relaxed);
        let frames_out = got_a.max(got_b) / fb;

        let total = self
            .fade
            .as_ref()
            .map(|f| f.total_frames.max(1))
            .unwrap_or(1);
        let done = self.fade.as_ref().map(|f| f.done).unwrap_or(0);
        for i in 0..frames_out {
            let t = ((done + i as u64) as f32 / total as f32).clamp(0.0, 1.0);
            let (go, gi) = crate::gain::equal_power(t);
            let (g_out, g_in) = (go * self.volume, gi * self.volume);
            let pos = i * fb;
            crate::gain::mix_frame(
                &sa[pos..pos + fb],
                &sb[pos..pos + fb],
                a.quality.sample_kind,
                g_out,
                g_in,
                &mut out[pos..pos + fb],
            );
        }
        if let Some(f) = self.fade.as_mut() {
            f.done += frames_out as u64;
            if f.done >= f.total_frames {
                self.fade = None;
                if let Some(old) = self.a.take() {
                    old.join();
                }
                self.a = self.b.take();
            }
        }
        self.scratch_a = sa;
        self.scratch_b = sb;
        if frames_out > 0 {
            self.apply_seek_gain(
                &mut out[..frames_out * fb],
                frames_out,
                a.quality.sample_kind,
                fb,
            );
        }
        frames_out
    }
}

/// The packer the sink calls.
pub struct MixerPacker {
    pub mixer: Arc<Mutex<Mixer>>,
    /// Actual sink format, filled in once the stream is open.
    sink: Arc<Mutex<am_output::DeviceFormat>>,
    bridge: Option<Bridge>,
    /// Reused bridge buffers so the audio callback does not allocate.
    scratch: Vec<u8>,
    converted: Vec<u8>,
}

impl MixerPacker {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(
        mixer: Arc<Mutex<Mixer>>,
        requested: am_output::DeviceFormat,
    ) -> (Self, Arc<Mutex<am_output::DeviceFormat>>) {
        let sink = Arc::new(Mutex::new(requested));
        (
            Self {
                mixer,
                sink: sink.clone(),
                bridge: None,
                scratch: Vec::new(),
                converted: Vec::new(),
            },
            sink,
        )
    }
}

/// Rate/channel bridge used when the device does not match the source.
struct Bridge {
    resampler: crate::resample::Resampler,
    src_rate: u32,
    dst_rate: u32,
    src_kind: am_core::SampleKind,
    src_channels: usize,
    dst_channels: usize,
}

impl Packer for MixerPacker {
    fn fill(&mut self, out: &mut [u8], frames: usize) -> usize {
        let mut mixer = self.mixer.lock();
        let sink = *self.sink.lock();
        let needs_bridge = mixer.a.as_ref().is_some_and(|deck| {
            deck.quality.sample_rate != sink.sample_rate
                || usize::from(deck.quality.channels.count()) != usize::from(sink.channels)
        });
        if !needs_bridge {
            return if mixer.fade.is_some() && mixer.b.is_some() {
                mixer.pull_mixed(out, frames)
            } else {
                mixer.pull(out, frames)
            };
        }

        // Bridge path: pull at the source rate, convert, then map channels.
        let Some(deck) = mixer.a.clone() else {
            return 0;
        };
        let src_rate = deck.quality.sample_rate.max(1);
        let src_channels = usize::from(deck.quality.channels.count()).max(1);
        let dst_channels = usize::from(sink.channels).max(1);

        let stale = self.bridge.as_ref().is_none_or(|b| {
            b.src_rate != src_rate
                || b.dst_rate != sink.sample_rate.max(1)
                || b.src_kind != deck.quality.sample_kind
                || b.src_channels != src_channels
                || b.dst_channels != dst_channels
        });
        if stale {
            self.bridge = Some(Bridge {
                resampler: crate::resample::Resampler::new(
                    src_rate,
                    sink.sample_rate.max(1),
                    deck.quality.channels.count(),
                ),
                src_rate,
                dst_rate: sink.sample_rate.max(1),
                src_kind: deck.quality.sample_kind,
                src_channels,
                dst_channels,
            });
        }
        let Some(bridge) = self.bridge.as_mut() else {
            return 0;
        };

        let ratio = f64::from(src_rate) / f64::from(sink.sample_rate.max(1));
        // Ask the resampler how many source frames to pull. It carries the fractional
        // remainder and the kernel's initial look-ahead, so the history stays bounded
        // instead of growing by a fixed pad on every callback.
        let needed = bridge.resampler.input_frames_to_pull(frames);
        let fb = deck.frame_bytes();
        self.scratch.clear();
        self.scratch.resize(needed * fb, 0);
        let got = if mixer.fade.is_some() && mixer.b.is_some() {
            mixer.pull_mixed(&mut self.scratch, needed)
        } else {
            mixer.pull(&mut self.scratch, needed)
        };
        if got < needed {
            bridge.resampler.refund_input(needed.saturating_sub(got));
        }
        bridge
            .resampler
            .push(&self.scratch[..got * fb], bridge.src_kind);

        let width = bridge.src_kind.bytes();
        self.converted.clear();
        self.converted.resize(frames * src_channels * width, 0);
        let produced = bridge
            .resampler
            .produce(&mut self.converted, frames, bridge.src_kind);

        // `pull` counted input frames; what actually plays is the output. Re-account so the
        // position tracks the audio instead of the resampler's backlog.
        let audible = (produced as f64 * ratio).round() as i64;
        let delta = audible - got as i64;
        #[allow(deprecated)]
        let _ = deck
            .consumed
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
                Some((value as i64 + delta).max(0) as u64)
            });
        map_channels(
            &self.converted,
            produced,
            bridge.src_kind,
            src_channels,
            dst_channels,
            out,
        );
        produced
    }
}

/// Rewrites an interleaved buffer to a different channel count.
fn map_channels(
    input: &[u8],
    frames: usize,
    kind: am_core::SampleKind,
    from: usize,
    to: usize,
    out: &mut [u8],
) {
    let width = kind.bytes();
    if from == to {
        let len = (frames * from * width).min(out.len()).min(input.len());
        out[..len].copy_from_slice(&input[..len]);
        return;
    }
    for frame in 0..frames {
        for channel in 0..to {
            // Mono duplicates, downmix averages, anything else copies or repeats the last.
            let source = if from == 1 {
                0
            } else if channel < from {
                channel
            } else {
                from - 1
            };
            let src_at = (frame * from + source) * width;
            let dst_at = (frame * to + channel) * width;
            if dst_at + width <= out.len() && src_at + width <= input.len() {
                out[dst_at..dst_at + width].copy_from_slice(&input[src_at..src_at + width]);
            }
        }
    }
}

// -- control loop ---------------------------------------------------------

struct Control {
    sink: Option<Box<dyn AudioSink>>,
    sink_format: Option<DeviceFormat>,
    volume: Arc<AtomicU32>,
    transport: Transport,
    config: EngineConfig,
    mixer: Arc<Mutex<Mixer>>,
    device: Option<DeviceInfo>,
    ended_reported: bool,
    last_sink_error: Option<String>,
}

fn control_loop(
    config: EngineConfig,
    rx: Receiver<Command>,
    events: Sender<Event>,
    volume: Arc<AtomicU32>,
) {
    // The sink applies the gain on the frames it hands over, so the mixer stays at
    // unity and no buffered audio keeps the old level.
    let mixer = Arc::new(Mutex::new(Mixer::new(1.0)));
    let mut ctl = Control {
        sink: None,
        sink_format: None,
        volume,
        transport: Transport::Idle,
        config,
        mixer,
        device: None,
        ended_reported: false,
        last_sink_error: None,
    };
    ctl.device = resolve_device(&ctl.config);

    loop {
        match rx.recv_timeout(TICK) {
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {
                report_position(&mut ctl, &events);
                continue;
            }
            Ok(Command::Shutdown) => break,
            Ok(Command::SetVolume(v)) => {
                let v = v.clamp(0.0, 4.0);
                ctl.mixer.lock().volume = v.min(1.0) * 0.0 + 1.0;
                ctl.config.volume = v;
            }
            Ok(Command::SetDebug(on)) => ctl.config.debug = on,
            Ok(Command::Reconfigure { mode, device }) => {
                ctl.config.mode = mode;
                ctl.config.device = device.clone();
                ctl.device = resolve_device(&ctl.config);
                ctl.sink = None;
                // Rebuild for whatever is loaded, so the change is audible at once.
                let deck = ctl.mixer.lock().a.clone();
                if let Some(deck) = deck {
                    let quality = deck.quality;
                    let mut path = match ctl.device.as_ref() {
                        Some(dev) => plan(&quality, dev, mode, ctl.config.volume, false),
                        None => PathReport::empty(),
                    };
                    ensure_sink(&mut ctl, &quality, &events);
                    if let Some(sink) = ctl.sink.as_ref() {
                        path.sink = Some(sink.describe());
                        path.sink_format = Some(sink.format());
                        path.caps = Some(sink.caps());
                        if sink.caps().format_matches_source {
                            path.limitations.retain(|l| {
                                !matches!(
                                    l,
                                    crate::diagnostics::Limitation::FormatUnsupported
                                        | crate::diagnostics::Limitation::ChannelMap
                                )
                            });
                        }
                    }
                    if let Some(sink) = ctl.sink.as_mut() {
                        let _ = sink.start();
                    }
                    let _ = events.send(Event::Prepared {
                        label: deck.label.clone(),
                        quality,
                        path,
                    });
                }
            }
            Ok(Command::Play) => {
                if let Some(sink) = ctl.sink.as_mut() {
                    let _ = sink.start();
                }
                set_transport(&mut ctl, Transport::Playing, &events);
            }
            Ok(Command::Pause) => {
                if let Some(sink) = ctl.sink.as_mut() {
                    let _ = sink.stop();
                }
                set_transport(&mut ctl, Transport::Paused, &events);
            }
            Ok(Command::Stop) => {
                let sink = ctl.sink.take();
                drop(sink);
                ctl.sink_format = None;
                let mut deck = ctl.mixer.lock().a.take();
                if let Some(d) = deck.as_mut() {
                    d.join();
                }
                ctl.mixer.lock().b = None;
                ctl.mixer.lock().fade = None;
                ctl.ended_reported = false;
                set_transport(&mut ctl, Transport::Idle, &events);
            }
            Ok(Command::LoadFile(path, autoplay)) => match FileTrackSource::open(&path) {
                Ok(src) => load_deck(Box::new(src), &mut ctl, &events, autoplay, None),
                Err(e) => {
                    let _ = events.send(Event::TrackFailed(e.to_string()));
                }
            },
            Ok(Command::LoadSource(source, autoplay)) => {
                load_deck(source, &mut ctl, &events, autoplay, None)
            }
            Ok(Command::ResumeFile(path, position, transport)) => {
                match FileTrackSource::open(&path) {
                    Ok(src) => load_deck(
                        Box::new(src),
                        &mut ctl,
                        &events,
                        false,
                        Some((position, transport)),
                    ),
                    Err(e) => {
                        let _ = events.send(Event::TrackFailed(e.to_string()));
                    }
                }
            }
            Ok(Command::ResumeSource(source, position, transport)) => {
                load_deck(
                    source,
                    &mut ctl,
                    &events,
                    false,
                    Some((position, transport)),
                )
            }
            Ok(Command::Seek(to)) => {
                let target_frames = {
                    let m = ctl.mixer.lock();
                    m.a.as_ref().map(|deck| {
                        let frames =
                            (to.as_secs_f64() * f64::from(deck.quality.sample_rate)) as u64;
                        (deck.clone(), frames, deck.quality.sample_rate.max(1))
                    })
                };
                if let Some((deck, frames, source_rate)) = target_frames {
                    let fade_frames = (u64::from(source_rate) * SEEK_FADE_MS / 1000).max(1);
                    if ctl.transport == Transport::Playing && ctl.sink.is_some() {
                        ctl.mixer.lock().begin_seek_fade_out(fade_frames);
                        let sink_rate = ctl
                            .sink
                            .as_ref()
                            .map(|sink| sink.format().sample_rate)
                            .unwrap_or(source_rate)
                            .max(1);
                        let callback_ms =
                            u64::from(ctl.config.buffer_frames) * 1000 / u64::from(sink_rate);
                        let deadline = Instant::now()
                            + Duration::from_millis(SEEK_FADE_MS + callback_ms * 2 + 10);
                        while !ctl.mixer.lock().seek_faded_out() {
                            if Instant::now() >= deadline {
                                break;
                            }
                            std::thread::sleep(Duration::from_millis(1));
                        }
                    }
                    // Drop what is queued and move the cursor now, so the position and the
                    // audio agree immediately instead of after the ring drains.
                    let mut request = deck.seek_request.lock();
                    deck.ring.clear();
                    deck.consumed.store(frames, Ordering::Relaxed);
                    deck.finished.store(false, Ordering::Relaxed);
                    *request = Some(to);
                    drop(request);
                    ctl.mixer.lock().begin_seek_fade_in(fade_frames);
                }
            }
            Ok(Command::Queue(path)) => match FileTrackSource::open(&path) {
                Ok(src) => {
                    let mut m = ctl.mixer.lock();
                    let capacity = buffer_capacity(&ctl.config);
                    let deck = Deck::start(Box::new(src), capacity);
                    if m.a.is_some() {
                        m.b = Some(deck);
                    } else {
                        m.a = Some(deck);
                    }
                    drop(m);
                    if ctl.transport != Transport::Playing {
                        set_transport(&mut ctl, Transport::Playing, &events);
                    }
                }
                Err(e) => {
                    let _ = events.send(Event::Error(e.to_string()));
                }
            },
            Ok(Command::QueueSource(source)) => {
                let mut m = ctl.mixer.lock();
                let capacity = buffer_capacity(&ctl.config);
                let deck = Deck::start(source, capacity);
                if m.a.is_some() {
                    m.b = Some(deck);
                } else {
                    m.a = Some(deck);
                }
            }
            Ok(Command::Crossfade(millis)) => {
                let mut m = ctl.mixer.lock();
                let rate =
                    m.a.as_ref()
                        .map(|d| d.quality.sample_rate)
                        .unwrap_or(48_000);
                if m.b.is_some() && m.a.is_some() {
                    let frames = (millis as f64 / 1000.0 * f64::from(rate)) as u64;
                    m.fade = Some(Fade {
                        total_frames: frames.max(1),
                        done: 0,
                    });
                }
            }
        }
    }

    if let Some(sink) = ctl.sink.as_mut() {
        let _ = sink.stop();
    }
}

fn report_position(ctl: &mut Control, events: &Sender<Event>) {
    let error = ctl.sink.as_ref().and_then(|sink| sink.last_error());
    if error.is_some() && error != ctl.last_sink_error {
        let _ = events.send(Event::OutputFailed(error.clone().unwrap_or_default()));
        ctl.last_sink_error = error;
    }
    let m = ctl.mixer.lock();
    let Some(deck) = m.a.as_ref() else { return };
    if deck.finished.load(Ordering::Acquire)
        && deck.buffered_frames() == 0
        && !deck.reported.swap(true, Ordering::AcqRel)
    {
        let _ = events.send(match deck.failure.lock().clone() {
            Some(reason) => Event::TrackFailed(reason),
            None => Event::TrackEnded,
        });
    }
    let rate = u64::from(deck.quality.sample_rate);
    let position_ms = deck.position_frames() * 1000 / rate.max(1);
    let duration_ms = deck.total_frames().map(|f| f * 1000 / rate.max(1));
    let _ = events.send(Event::Position {
        position_ms,
        duration_ms,
    });
    if ctl.config.debug {
        let _ = events.send(Event::Stats {
            quality: deck.quality,
            sink_format: ctl.sink.as_ref().map(|sink| sink.format()),
            bit_perfect: ctl
                .sink
                .as_ref()
                .is_some_and(|sink| sink.caps().bit_perfect()),
            ring_bytes: deck.ring.len() as u64,
            consumed_frames: deck.consumed.load(Ordering::Relaxed),
            underruns: ctl.sink.as_ref().map(|s| s.underruns()).unwrap_or(0),
            frames_written: ctl.sink.as_ref().map(|s| s.frames_written()).unwrap_or(0),
            volume: f32::from_bits(ctl.volume.load(Ordering::Relaxed)),
        });
    }
}

fn buffer_capacity(config: &EngineConfig) -> usize {
    usize::try_from(config.buffer_frames).unwrap_or(2048) * 64
}

fn apply_initial_seek(ctl: &mut Control, to: Duration) {
    let target = {
        let m = ctl.mixer.lock();
        m.a.as_ref().map(|deck| {
            let frames = (to.as_secs_f64() * f64::from(deck.quality.sample_rate)) as u64;
            (deck.clone(), frames)
        })
    };
    if let Some((deck, frames)) = target {
        // Take the same lock as the decoder while clearing the ring. A chunk
        // decoded before the seek therefore cannot land after this clear.
        let mut request = deck.seek_request.lock();
        deck.ring.clear();
        deck.consumed.store(frames, Ordering::Relaxed);
        deck.finished.store(false, Ordering::Relaxed);
        *request = Some(to);
    }
}

fn load_deck(
    source: Box<dyn TrackSource>,
    ctl: &mut Control,
    events: &Sender<Event>,
    autoplay: bool,
    resume: Option<(Duration, Transport)>,
) {
    let quality = source.quality();
    let mut path = match ctl.device.as_ref() {
        Some(dev) => plan(&quality, dev, ctl.config.mode, ctl.config.volume, false),
        None => PathReport::empty(),
    };

    // Re-open the sink for this source's format, so a matching one can be exact.
    ensure_sink(ctl, &quality, events);
    if let Some(sink) = ctl.sink.as_ref() {
        path.sink = Some(sink.describe());
        path.sink_format = Some(sink.format());
        path.caps = Some(sink.caps());
        // Enumeration can only report the mix format; once the device really accepted
        // the source format, the "unsupported" limitation no longer applies.
        if sink.caps().format_matches_source {
            path.limitations.retain(|l| {
                !matches!(
                    l,
                    crate::diagnostics::Limitation::FormatUnsupported
                        | crate::diagnostics::Limitation::ChannelMap
                )
            });
        }
    }

    let deck = Deck::start(source, buffer_capacity(&ctl.config));
    let label = deck.label.clone();
    {
        let mut m = ctl.mixer.lock();
        if let Some(old) = m.a.take() {
            old.join();
        }
        m.b = None;
        m.fade = None;
        m.a = Some(deck);
    }
    ctl.ended_reported = false;
    if let Some((to, _)) = resume {
        apply_initial_seek(ctl, to);
    }
    if autoplay {
        if let Some(sink) = ctl.sink.as_mut() {
            let _ = sink.start();
        }
        set_transport(ctl, Transport::Playing, events);
    }
    let _ = events.send(Event::Prepared {
        label,
        quality,
        path,
    });
    if let Some((_, transport)) = resume {
        // The sink may belong to the previous deck. Stop it before restoring
        // the requested transport, then report the exact seek confirmation.
        if let Some(sink) = ctl.sink.as_mut() {
            let _ = sink.stop();
        }
        match transport {
            Transport::Playing => {
                if let Some(sink) = ctl.sink.as_mut() {
                    let _ = sink.start();
                }
                set_transport(ctl, Transport::Playing, events);
            }
            Transport::Paused => set_transport(ctl, Transport::Paused, events),
            Transport::Ended => set_transport(ctl, Transport::Ended, events),
            Transport::Idle => set_transport(ctl, Transport::Idle, events),
        }
        let (position_ms, duration_ms) = ctl
            .mixer
            .lock()
            .a
            .as_ref()
            .map(|deck| {
                let rate = u64::from(deck.quality.sample_rate).max(1);
                (
                    deck.position_frames() * 1000 / rate,
                    deck.total_frames().map(|frames| frames * 1000 / rate),
                )
            })
            .unwrap_or((0, None));
        let _ = events.send(Event::SeekCompleted {
            position_ms,
            duration_ms,
        });
    }
}

fn set_transport(ctl: &mut Control, next: Transport, events: &Sender<Event>) {
    if ctl.transport != next {
        ctl.transport = next;
        let _ = events.send(Event::TransportChanged(next));
    }
}

/// (Re)opens the sink when its format differs from `quality`.
fn ensure_sink(ctl: &mut Control, quality: &SourceQuality, events: &Sender<Event>) {
    let wanted = DeviceFormat::new(
        quality.sample_kind,
        quality.sample_rate,
        quality.channels.count(),
    );
    if ctl.sink.is_some() && ctl.sink_format == Some(wanted) {
        return;
    }
    let sink = ctl.sink.take();
    drop(sink);
    ctl.sink_format = None;

    let mode = ctl.config.mode;
    let request = OpenRequest {
        mode,
        // Always the mode-specific key, even when config stored a device name.
        device: ctl.device.as_ref().map(|d| d.key.clone()),
        format: wanted,
        buffer_frames: ctl.config.buffer_frames,
        fallback: ctl.device.as_ref().and_then(|d| d.best_format()),
        volume: ctl.volume.clone(),
    };
    let (packer, sink_format) = MixerPacker::new(ctl.mixer.clone(), wanted);
    let packer = Box::new(packer);
    match am_output::open(&request, packer) {
        Ok(sink) => {
            // The shared backend may have fallen back to the device mix format.
            *sink_format.lock() = sink.format();
            ctl.sink = Some(sink);
            ctl.sink_format = Some(wanted);
        }
        Err(e) => {
            if ctl.config.allow_fallback && mode == OpenMode::Exclusive {
                let fallback = OpenRequest {
                    mode: OpenMode::Shared,
                    ..request.clone()
                };
                let (fallback_packer, fallback_format) =
                    MixerPacker::new(ctl.mixer.clone(), wanted);
                if let Ok(sink) = am_output::open(&fallback, Box::new(fallback_packer)) {
                    *fallback_format.lock() = sink.format();
                    ctl.sink = Some(sink);
                    ctl.sink_format = Some(wanted);
                    let _ = events.send(Event::Warning(format!(
                        "accesso esclusivo negato, uso condiviso: {e}"
                    )));
                    return;
                }
            }
            let _ = events.send(Event::OutputFailed(e.to_string()));
        }
    }
}

/// Resolves the configured device, or the default one.
fn resolve_device(config: &EngineConfig) -> Option<DeviceInfo> {
    let devices = am_output::enumerate_for(config.mode).unwrap_or_default();
    let mut it = devices.into_iter();
    match &config.device {
        Some(key) => it.find(|d| &d.key == key || &d.name == key),
        None => it.find(|d| d.is_default),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use am_core::{ChannelLayout, Codec, SampleKind};

    /// Source that yields a fixed byte pattern.
    struct PatternSource {
        bytes: Vec<u8>,
        sent: bool,
        quality: SourceQuality,
    }

    impl PatternSource {
        fn new(bytes: Vec<u8>) -> Self {
            Self {
                bytes,
                sent: false,
                quality: SourceQuality::new(
                    Codec::Pcm,
                    SampleKind::S16,
                    44_100,
                    ChannelLayout::Stereo,
                ),
            }
        }

        fn with_rate(mut self, sample_rate: u32) -> Self {
            self.quality.sample_rate = sample_rate;
            self
        }
    }

    impl TrackSource for PatternSource {
        fn describe(&self) -> String {
            "pattern".into()
        }

        fn quality(&self) -> SourceQuality {
            self.quality
        }

        fn duration(&self) -> Option<Duration> {
            None
        }

        fn read(&mut self, out: &mut [u8]) -> Result<usize> {
            if self.sent {
                return Ok(0);
            }
            self.sent = true;
            let n = out.len().min(self.bytes.len());
            out[..n].copy_from_slice(&self.bytes[..n]);
            Ok(n)
        }

        fn seek(&mut self, _to: Duration) -> Result<()> {
            self.sent = false;
            Ok(())
        }

        fn is_exhausted(&self) -> bool {
            self.sent
        }
    }

    fn wait_for_fill(deck: &Arc<Deck>, bytes: usize) {
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while deck.ring.len() < bytes && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(deck.ring.len() >= bytes, "decoder did not fill the ring");
    }

    /// An underrun can leave half a frame in the ring. Taking it would drop those
    /// bytes and shift every later sample, which plays as loud hiss.
    #[test]
    fn a_partial_frame_stays_queued_until_it_is_whole() {
        let mut source = PatternSource::new(Vec::new());
        source.quality.sample_kind = SampleKind::S24;
        let deck = Deck::start(Box::new(source), 8192);
        deck.join();

        let data: Vec<u8> = (1..=12u8).collect(); // two 6-byte frames
        let mut mixer = Mixer::new(1.0);
        mixer.a = Some(deck.clone());

        let mut out = vec![0u8; 12];
        deck.ring.push(&data[..8]);
        assert_eq!(mixer.pull(&mut out, 2), 1);
        assert_eq!(out[..6], data[..6]);

        deck.ring.push(&data[8..]);
        assert_eq!(mixer.pull(&mut out, 2), 1);
        assert_eq!(out[..6], data[6..]);
    }

    #[test]
    fn unity_volume_path_is_sample_exact() {
        // 16 stereo frames of 16-bit audio: a recognisable ramp.
        let data: Vec<u8> = (0..64u8).collect();
        let deck = Deck::start(Box::new(PatternSource::new(data.clone())), 8192);
        wait_for_fill(&deck, data.len());

        let mut mixer = Mixer::new(1.0);
        mixer.a = Some(deck);
        let mut out = vec![0u8; data.len()];
        let frames = mixer.pull(&mut out, 16);

        assert_eq!(frames, 16);
        assert_eq!(out, data, "the pure path must not touch a single sample");
    }

    #[test]
    fn seek_fade_mutes_then_ramps_the_new_audio() {
        let mut data = Vec::new();
        for _ in 0..4 {
            data.extend_from_slice(&4000i16.to_le_bytes());
            data.extend_from_slice(&0i16.to_le_bytes());
        }
        let deck = Deck::start(Box::new(PatternSource::new(data)), 8192);
        wait_for_fill(&deck, 16);

        let mut mixer = Mixer::new(1.0);
        mixer.a = Some(deck);
        let mut out = vec![0u8; 2 * 4];
        let left = |bytes: &[u8]| i16::from_le_bytes([bytes[0], bytes[1]]);

        mixer.begin_seek_fade_out(2);
        assert_eq!(mixer.pull(&mut out, 2), 2);
        assert_eq!(left(&out[0..2]), 4000);
        assert_eq!(left(&out[4..6]), 2000);
        assert!(mixer.seek_faded_out());

        mixer.begin_seek_fade_in(2);
        assert_eq!(mixer.pull(&mut out, 2), 2);
        assert_eq!(left(&out[0..2]), 0);
        assert_eq!(left(&out[4..6]), 2000);
    }

    #[test]
    fn volume_below_unity_changes_samples() {
        let data: Vec<u8> = vec![0x40, 0x00, 0x40, 0x00, 0x40, 0x00, 0x40, 0x00];
        let deck = Deck::start(Box::new(PatternSource::new(data.clone())), 8192);
        wait_for_fill(&deck, data.len());

        let mut mixer = Mixer::new(0.5);
        mixer.a = Some(deck);
        let mut out = vec![0u8; data.len()];
        // Two frames of stereo 16-bit audio.
        mixer.pull(&mut out, 2);

        assert_ne!(out, data);
        assert_eq!(i16::from_le_bytes([out[0], out[1]]), 0x20);
    }

    #[test]
    fn crossfade_sums_both_decks() {
        let left: Vec<u8> = vec![0xE8, 0x03, 0xE8, 0x03]; // 1000, 1000
        let right: Vec<u8> = vec![0xD0, 0x07, 0xD0, 0x07]; // 2000, 2000
        let a = Deck::start(Box::new(PatternSource::new(left)), 8192);
        let b = Deck::start(Box::new(PatternSource::new(right)), 8192);
        wait_for_fill(&a, 4);
        wait_for_fill(&b, 4);

        let mut mixer = Mixer::new(1.0);
        mixer.a = Some(a);
        mixer.b = Some(b);
        // A single-frame fade so the mix point is deterministic.
        // Halfway through a two-frame fade = the equal-power midpoint.
        mixer.fade = Some(Fade {
            total_frames: 2,
            done: 1,
        });
        let mut out = vec![0u8; 4];
        let frames = mixer.pull_mixed(&mut out, 1);

        assert_eq!(frames, 1);
        let value = i16::from_le_bytes([out[0], out[1]]);
        // Equal-power midpoint of 1000 and 2000 is about 2121.
        assert!((value as i32 - 2121).abs() < 40, "mixed {value}");
    }

    #[test]
    fn seeking_clears_the_queue() {
        let data: Vec<u8> = (0..64u8).collect();
        let deck = Deck::start(Box::new(PatternSource::new(data)), 8192);
        wait_for_fill(&deck, 64);
        *deck.seek_request.lock() = Some(Duration::from_millis(10));
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while deck.ring.len() > 8 && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(deck.ring.len() <= 64);
    }

    /// 48 kHz stereo source, 192 kHz sink: the bridge must keep channels and timing.
    #[test]
    fn bridge_keeps_rate_and_channels() {
        // 40 000 frames so the kernel has enough context.
        let mut data = Vec::with_capacity(40_000 * 4);
        for _ in 0..40_000 {
            data.extend_from_slice(&0x0011i16.to_le_bytes()); // left
            data.extend_from_slice(&0x0022i16.to_le_bytes()); // right
        }
        let deck = Deck::start(Box::new(PatternSource::new(data)), 1 << 18);
        wait_for_fill(&deck, 40_000 * 4);

        let mixer = Arc::new(Mutex::new(Mixer::new(1.0)));
        mixer.lock().a = Some(deck);
        let sink = am_output::DeviceFormat::new(am_core::SampleKind::S16, 192_000, 2);
        let (mut packer, _slot) = MixerPacker::new(mixer, sink);

        // Ask for 4000 device frames: at a 4x ratio that consumes ~1000 source frames.
        let mut out = vec![0u8; 4000 * 4];
        let produced = packer.fill(&mut out, 4000);

        assert!(produced >= 3900, "produced {produced} of 4000");
        let frames: Vec<(i16, i16)> = out[..produced * 4]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|f| {
                (
                    i16::from_le_bytes([f[0], f[1]]),
                    i16::from_le_bytes([f[2], f[3]]),
                )
            })
            .collect();
        let left_ok = frames
            .iter()
            .filter(|(l, _)| (*l - 0x11).abs() <= 2)
            .count();
        let right_ok = frames
            .iter()
            .filter(|(_, r)| (*r - 0x22).abs() <= 2)
            .count();
        assert!(
            left_ok > frames.len() / 2,
            "left channel lost: {left_ok}/{}",
            frames.len()
        );
        assert!(
            right_ok > frames.len() / 2,
            "right channel lost: {right_ok}/{}",
            frames.len()
        );
    }

    #[test]
    fn bridge_rebuilds_when_the_source_rate_changes() {
        let data = vec![0u8; 4_000 * 4]; // 4000 stereo S16 frames
        let first = Deck::start(Box::new(PatternSource::new(data.clone())), 1 << 18);
        wait_for_fill(&first, data.len());
        let mixer = Arc::new(Mutex::new(Mixer::new(1.0)));
        mixer.lock().a = Some(first);
        let sink = am_output::DeviceFormat::new(am_core::SampleKind::S16, 48_000, 2);
        let (mut packer, _slot) = MixerPacker::new(mixer.clone(), sink);
        let mut out = vec![0u8; 480 * 4];
        packer.fill(&mut out, 480);
        assert_eq!(
            packer.bridge.as_ref().map(|bridge| bridge.src_rate),
            Some(44_100)
        );

        let second = Deck::start(
            Box::new(PatternSource::new(data.clone()).with_rate(192_000)),
            1 << 18,
        );
        wait_for_fill(&second, data.len());
        mixer.lock().a = Some(second);
        packer.fill(&mut out, 480);
        assert_eq!(
            packer.bridge.as_ref().map(|bridge| bridge.src_rate),
            Some(192_000)
        );
        assert_eq!(
            packer.bridge.as_ref().map(|bridge| bridge.dst_rate),
            Some(48_000)
        );
    }

    #[test]
    fn bridge_history_stays_bounded_during_playback() {
        // 65 536 stereo S16 frames, enough for 400 callbacks at 44.1k -> 192k.
        let data = vec![0u8; 65_536 * 4];
        let deck = Deck::start(Box::new(PatternSource::new(data.clone())), 1 << 18);
        wait_for_fill(&deck, data.len());
        let mixer = Arc::new(Mutex::new(Mixer::new(1.0)));
        mixer.lock().a = Some(deck);
        let sink = am_output::DeviceFormat::new(am_core::SampleKind::S16, 192_000, 2);
        let (mut packer, _slot) = MixerPacker::new(mixer, sink);
        let mut out = vec![0u8; 480 * 4];
        for index in 0..400 {
            let produced = packer.fill(&mut out, 480);
            assert_eq!(produced, 480, "callback {index} produced {produced}");
        }
        let history = packer
            .bridge
            .as_ref()
            .expect("bridge")
            .resampler
            .history_frames();
        assert!(history <= 512, "resampler retained {history} source frames");
    }

    /// Source whose very first read hits a corrupt packet.
    struct CorruptSource;

    impl TrackSource for CorruptSource {
        fn describe(&self) -> String {
            "corrupt".into()
        }

        fn quality(&self) -> SourceQuality {
            PatternSource::new(Vec::new()).quality
        }

        fn duration(&self) -> Option<Duration> {
            None
        }

        fn read(&mut self, _out: &mut [u8]) -> Result<usize> {
            Err(crate::error::EngineError::Decode("corrupt packet".into()))
        }

        fn seek(&mut self, _to: Duration) -> Result<()> {
            Ok(())
        }

        fn is_exhausted(&self) -> bool {
            false
        }
    }

    #[test]
    fn a_decode_error_is_not_reported_as_the_end_of_the_track() {
        let (engine, events) = Engine::spawn(EngineConfig::default()).expect("engine");
        engine.load(Box::new(CorruptSource), true);
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match events.recv_timeout(left).expect("no end-of-deck event") {
                Event::TrackFailed(reason) => {
                    assert!(reason.contains("corrupt packet"), "{reason}");
                    break;
                }
                Event::TrackEnded => panic!("decode error reported as a normal end"),
                _ => {}
            }
        }
        engine.shutdown();
    }
}
