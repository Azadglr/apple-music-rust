//! Plays an animated cover: the H.264 file is decoded by Media Foundation on a
//! thread of its own, and only the latest frame is kept.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use rust_glass::Waker;

/// Wait before an interrupted cover is started again, doubled up to the last.
const FIRST_RETRY: Duration = Duration::from_millis(250);
const LAST_RETRY: Duration = Duration::from_secs(10);

pub(super) struct Frame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Decoding stops when this is dropped.
pub(super) struct MotionPlayer {
    frame: Arc<Mutex<Option<Frame>>>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl MotionPlayer {
    pub fn start(video: Vec<u8>, waker: Option<Waker>) -> Self {
        let frame = Arc::new(Mutex::new(None));
        let stop = Arc::new(AtomicBool::new(false));
        let (out, stopped) = (frame.clone(), stop.clone());
        let thread = std::thread::spawn(move || {
            let publish = |next: Frame| {
                *out.lock() = Some(next);
                if let Some(waker) = &waker {
                    waker.wake();
                }
            };
            // The decoder is shared with the rest of the system and may be taken
            // away: a cover on screen never stays still because of it.
            let mut wait = FIRST_RETRY;
            while !stopped.load(Ordering::Acquire) {
                let since = Instant::now();
                match platform::play(&video, &stopped, &publish) {
                    Ok(()) => {}
                    Err(error) => tracing::warn!(%error, "animated cover interrupted"),
                }
                if since.elapsed() > LAST_RETRY {
                    wait = FIRST_RETRY;
                }
                let again = Instant::now() + wait;
                while !stopped.load(Ordering::Acquire) && Instant::now() < again {
                    std::thread::sleep(Duration::from_millis(20));
                }
                wait = (wait * 2).min(LAST_RETRY);
            }
        });
        Self {
            frame,
            stop,
            thread: Some(thread),
        }
    }

    /// Asks the decoder to end, without waiting for it.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Release);
    }

    /// Whether the decoder has ended, so that dropping this takes no time.
    pub fn is_finished(&self) -> bool {
        self.thread
            .as_ref()
            .is_none_or(|thread| thread.is_finished())
    }

    /// The frame decoded since the last call, if any.
    pub fn take_frame(&self) -> Option<Frame> {
        self.frame.lock().take()
    }
}

impl Drop for MotionPlayer {
    fn drop(&mut self) {
        self.stop();
        if let Some(thread) = self.thread.take() {
            // Do not leave COM/Media Foundation threads and their allocations
            // alive after a card has scrolled out of view.
            let _ = thread.join();
        }
    }
}

#[cfg(windows)]
mod platform {
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::time::{Duration, Instant};

    use windows::core::{Result, GUID, HSTRING};
    use windows::Win32::Media::MediaFoundation::*;
    use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

    use super::Frame;

    const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

    /// Deletes the file Media Foundation reads from.
    struct TempFile(std::path::PathBuf);

    impl Drop for TempFile {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    pub(super) fn play(
        video: &[u8],
        stop: &AtomicBool,
        publish: &impl Fn(Frame),
    ) -> std::result::Result<(), String> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "am-cover-{}-{}.mp4",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let file = TempFile(std::env::temp_dir().join(name));
        std::fs::write(&file.0, video).map_err(|e| e.to_string())?;
        // SAFETY: COM and Media Foundation are started on this thread before use.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED)
                .ok()
                .map_err(|e| e.to_string())?;
            if let Err(error) = MFStartup(MF_VERSION, MFSTARTUP_LITE) {
                CoUninitialize();
                return Err(error.to_string());
            }
            let result = decode(&file.0, stop, publish).map_err(|e| e.to_string());
            let _ = MFShutdown();
            CoUninitialize();
            result
        }
    }

    unsafe fn open(path: &std::path::Path) -> Result<(IMFSourceReader, u32, u32)> {
        let mut attributes = None;
        MFCreateAttributes(&mut attributes, 1)?;
        let attributes = attributes.expect("attributes were just created");
        attributes.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?;
        let reader = MFCreateSourceReaderFromURL(&HSTRING::from(path.as_os_str()), &attributes)?;
        let wanted = MFCreateMediaType()?;
        wanted.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        wanted.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
        reader.SetCurrentMediaType(VIDEO, None, &wanted)?;
        let size = reader
            .GetCurrentMediaType(VIDEO)?
            .GetUINT64(&MF_MT_FRAME_SIZE)?;
        Ok((reader, (size >> 32) as u32, size as u32))
    }

    unsafe fn decode(
        path: &std::path::Path,
        stop: &AtomicBool,
        publish: &impl Fn(Frame),
    ) -> Result<()> {
        let (reader, width, height) = open(path)?;
        // The films of Apple start at ten seconds rather than at zero: times
        // are counted from the first picture, or it would stand still so long.
        let mut first = None;
        let mut start = Instant::now();
        let mut decoded = false;
        while !stop.load(Ordering::Acquire) {
            let (mut flags, mut time, mut sample) = (0u32, 0i64, None);
            reader.ReadSample(
                VIDEO,
                0,
                None,
                Some(&mut flags),
                Some(&mut time),
                Some(&mut sample),
            )?;
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                if !decoded {
                    break;
                }
                reader.SetCurrentPosition(&GUID::zeroed(), &PROPVARIANT::from(0i64))?;
                start = Instant::now();
                decoded = false;
                continue;
            }
            let Some(sample) = sample else { continue };
            decoded = true;
            // Times are in units of 100 ns.
            let time = time - *first.get_or_insert(time);
            let due = start + Duration::from_nanos(time.max(0) as u64 * 100);
            while !stop.load(Ordering::Acquire) {
                let now = Instant::now();
                if now >= due {
                    break;
                }
                std::thread::sleep(std::cmp::min(due - now, Duration::from_millis(10)));
            }
            if stop.load(Ordering::Acquire) {
                return Ok(());
            }
            let buffer = sample.ConvertToContiguousBuffer()?;
            let (mut data, mut length) = (std::ptr::null_mut(), 0u32);
            buffer.Lock(&mut data, None, Some(&mut length))?;
            let bytes = std::slice::from_raw_parts(data, length as usize);
            let frame = rgba(bytes, width, height);
            buffer.Unlock()?;
            if let Some(frame) = frame {
                publish(frame);
            }
        }
        Ok(())
    }

    /// RGB32 is stored as blue, green, red and an unused byte.
    ///
    /// The decoder pads the picture to whole macroblocks of 16 pixels: a
    /// 486 pixel cover arrives in rows of 496, to be cut back here.
    fn rgba(bytes: &[u8], width: u32, height: u32) -> Option<Frame> {
        let (columns, rows) = (width as usize, height as usize);
        let padded = columns.next_multiple_of(16);
        let stride = if bytes.len() >= padded * rows * 4 {
            padded * 4
        } else {
            columns * 4
        };
        let mut rgba = Vec::with_capacity(columns * rows * 4);
        for row in 0..rows {
            let start = row * stride;
            rgba.extend_from_slice(bytes.get(start..start + columns * 4)?);
        }
        for pixel in rgba.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
            pixel[3] = 255;
        }
        Some(Frame {
            width,
            height,
            rgba,
        })
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn blue_and_red_trade_places() {
            let frame = rgba(&[1, 2, 3, 0, 9, 9, 9, 9], 1, 1).expect("frame");
            assert_eq!(frame.rgba, [3, 2, 1, 255]);
        }

        #[test]
        fn the_padding_of_each_row_is_cut() {
            let mut bytes = vec![0; 16 * 2 * 4];
            bytes[..4].copy_from_slice(&[1, 2, 3, 0]);
            bytes[64..68].copy_from_slice(&[4, 5, 6, 0]);
            let frame = rgba(&bytes, 1, 2).expect("frame");
            assert_eq!(frame.rgba, [3, 2, 1, 255, 6, 5, 4, 255]);
        }

        /// Needs a real cover video: set AM_COVER_MP4 to one.
        #[test]
        #[ignore]
        fn decodes_a_downloaded_cover() {
            let path = std::env::var("AM_COVER_MP4").expect("AM_COVER_MP4");
            let video = std::fs::read(path).expect("video");
            let stop = AtomicBool::new(false);
            let frames = std::cell::RefCell::new(Vec::new());
            play(&video, &stop, &|frame: Frame| {
                let mut frames = frames.borrow_mut();
                frames.push((frame.width, frame.height));
                if frames.len() == 30 {
                    stop.store(true, Ordering::Relaxed);
                }
            })
            .expect("decode");
            let frames = frames.into_inner();
            println!("{} frames of {:?}", frames.len(), frames.first());
            assert_eq!(frames.len(), 30);
        }
    }
}

#[cfg(not(windows))]
mod platform {
    use std::sync::atomic::AtomicBool;

    use super::Frame;

    pub(super) fn play(_: &[u8], _: &AtomicBool, _: &impl Fn(Frame)) -> Result<(), String> {
        Err("animated covers need Media Foundation".into())
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    /// Twelve at once, as many as a full page, for longer than the video.
    /// Needs a real cover video: set AM_COVER_MP4 to one.
    #[test]
    #[ignore = "needs a cover video in AM_COVER_MP4"]
    fn many_covers_keep_moving_past_their_end() {
        let path = std::env::var("AM_COVER_MP4").expect("AM_COVER_MP4");
        let video = std::fs::read(path).expect("video");
        let players: Vec<_> = (0..12)
            .map(|_| MotionPlayer::start(video.clone(), None))
            .collect();
        let start = Instant::now();
        let mut last = vec![start; players.len()];
        let mut longest = vec![Duration::ZERO; players.len()];
        let mut frames = vec![0u32; players.len()];
        while start.elapsed() < Duration::from_secs(40) {
            for (index, player) in players.iter().enumerate() {
                if player.take_frame().is_some() {
                    // The first picture takes the time to open the file.
                    if frames[index] > 0 {
                        longest[index] = longest[index].max(last[index].elapsed());
                    }
                    last[index] = Instant::now();
                    frames[index] += 1;
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        println!("frames {frames:?}\nlongest stop {longest:?}");
        assert!(last.iter().all(|at| at.elapsed() < Duration::from_secs(1)));
        assert!(longest.iter().all(|stop| *stop < Duration::from_secs(1)));
    }

    #[test]
    fn a_stopped_player_ends_even_while_it_waits_to_try_again() {
        let player = MotionPlayer::start(b"not a video".to_vec(), None);
        std::thread::sleep(Duration::from_millis(400));
        assert!(!player.is_finished(), "it goes on trying");
        player.stop();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !player.is_finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(player.is_finished());
    }
}
