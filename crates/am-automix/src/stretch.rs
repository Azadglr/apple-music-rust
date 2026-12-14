//! WSOLA time-stretching.
//!
//! Waveform-similarity overlap-add moves the analysis hop so consecutive frames join
//! at a similar phase, which is what keeps a stretched signal from sounding doubled or
//! phasey. It is used for tempo matching only; pitch is preserved by construction.
//!
//! The class is streaming: `process` takes whatever is available and returns whatever
//! can already be synthesised, so the caller can feed it in blocks.

/// Frames are this long (at 44.1–192 kHz this is 5–23 ms).
const FRAME: usize = 1024;
/// Overlap between frames.
const HOP: usize = FRAME / 4;
/// How far the alignment search may move the analysis point.
const SEARCH: usize = 256;

/// Streaming stretcher.
#[derive(Debug, Clone)]
pub struct Wsola {
    /// Output samples per input sample (`1.0` = identity).
    rate: f32,
    pending: Vec<f32>,
    in_pos: usize,
    window: Vec<f32>,
    tail: Vec<f32>,
    produced: u64,
}

impl Wsola {
    /// `rate > 1` plays faster (shorter), `rate < 1` slower (longer).
    pub fn new(rate: f32) -> Self {
        let rate = rate.clamp(0.5, 2.0);
        let window = (0..FRAME)
            .map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / FRAME as f32).cos())
            .collect();
        Self {
            rate,
            pending: Vec::new(),
            in_pos: 0,
            window,
            tail: Vec::new(),
            produced: 0,
        }
    }

    pub fn rate(&self) -> f32 {
        self.rate
    }

    /// Samples returned so far; the caller uses it to keep buffers bounded.
    pub fn produced(&self) -> u64 {
        self.produced
    }

    /// Adds input and returns every frame that can be built.
    pub fn process(&mut self, input: &[f32]) -> Vec<f32> {
        self.pending.extend_from_slice(input);
        let analysis_hop = (HOP as f32 * self.rate).round() as usize;
        let mut out = Vec::new();

        while self.in_pos + FRAME + SEARCH <= self.pending.len() {
            let target = self.in_pos;
            let start = if self.tail.is_empty() {
                target
            } else {
                self.best_offset(target)
            };

            let mut frame = vec![0f32; FRAME];
            for (i, slot) in frame.iter_mut().enumerate() {
                *slot = self.pending[start + i] * self.window[i];
            }

            // Overlap the previous tail, then keep the new one.
            if !self.tail.is_empty() {
                for (i, value) in frame.iter_mut().take(HOP).enumerate() {
                    *value += self.tail[i];
                }
            }
            out.extend_from_slice(&frame[..HOP]);
            self.tail = frame[HOP..].to_vec();

            self.produced += HOP as u64;
            self.in_pos = start + analysis_hop;

            // Drop consumed history so the buffer does not grow forever.
            if self.in_pos > 4 * FRAME {
                self.pending.drain(..self.in_pos - 2 * FRAME);
                self.in_pos = 2 * FRAME;
            }
        }
        out
    }

    /// Finds the offset near `target` whose first samples best match `tail`.
    fn best_offset(&self, target: usize) -> usize {
        let low = target.saturating_sub(SEARCH);
        let high = (target + SEARCH).min(self.pending.len().saturating_sub(FRAME));
        if high <= low {
            return target;
        }
        let mut best = target;
        let mut best_score = f32::MIN;
        for candidate in low..=high {
            let mut score = 0f32;
            for (i, value) in self.tail.iter().take(HOP).enumerate() {
                score += value * self.pending[candidate + i];
            }
            if score > best_score {
                best_score = score;
                best = candidate;
            }
        }
        best
    }

    /// Flushes the tail with a short fade so the stream does not click.
    pub fn finish(&mut self) -> Vec<f32> {
        let tail = std::mem::take(&mut self.tail);
        let mut out = Vec::with_capacity(tail.len());
        let len = tail.len();
        for (i, value) in tail.into_iter().enumerate() {
            let gain = 1.0 - i as f32 / len.max(1) as f32;
            out.push(value * gain);
        }
        self.produced += out.len() as u64;
        out
    }

    /// Resets the position, keeping the rate.
    pub fn reset(&mut self) {
        self.pending.clear();
        self.in_pos = 0;
        self.tail.clear();
        self.produced = 0;
    }
}

/// Convenience: stretch a whole buffer at once.
pub fn stretch(input: &[f32], rate: f32) -> Vec<f32> {
    let mut wsola = Wsola::new(rate);
    let mut out = wsola.process(input);
    out.extend(wsola.finish());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(freq: f32, len: usize) -> Vec<f32> {
        (0..len)
            .map(|i| (2.0 * std::f32::consts::PI * freq * i as f32 / 48_000.0).sin() * 0.5)
            .collect()
    }

    /// Rough zero-crossing frequency estimate.
    fn estimate_freq(samples: &[f32], rate: u32) -> f32 {
        let crossings = samples
            .windows(2)
            .filter(|w| w[0] <= 0.0 && w[1] > 0.0)
            .count();
        crossings as f32 * rate as f32 / samples.len() as f32
    }

    #[test]
    fn duration_scales_inversely_with_rate() {
        let input = tone(440.0, 48_000);
        let faster = stretch(&input, 1.25);
        let slower = stretch(&input, 0.8);
        assert!(
            (faster.len() as f32 - 48_000.0 / 1.25).abs() < 3_000.0,
            "{}",
            faster.len()
        );
        assert!(
            (slower.len() as f32 - 48_000.0 / 0.8).abs() < 4_000.0,
            "{}",
            slower.len()
        );
    }

    #[test]
    fn pitch_is_preserved() {
        let input = tone(440.0, 48_000);
        let out = stretch(&input, 1.2);
        let freq = estimate_freq(&out, 48_000);
        assert!((freq - 440.0).abs() < 25.0, "estimated {freq}");
    }

    #[test]
    fn identity_rate_keeps_the_signal() {
        let input = tone(220.0, 24_000);
        let out = stretch(&input, 1.0);
        assert!((out.len() as i64 - input.len() as i64).abs() < 2_000);
        let freq = estimate_freq(&out, 48_000);
        assert!((freq - 220.0).abs() < 15.0, "estimated {freq}");
    }

    #[test]
    fn empty_input_produces_nothing() {
        let mut w = Wsola::new(1.0);
        assert!(w.process(&[]).is_empty());
        assert!(w.finish().is_empty());
    }

    #[test]
    fn reset_clears_position() {
        let mut w = Wsola::new(1.0);
        w.process(&tone(440.0, 8_000));
        w.reset();
        assert_eq!(w.produced(), 0);
        assert!(w.process(&[]).is_empty());
    }

    #[test]
    fn rate_is_clamped() {
        assert_eq!(Wsola::new(0.1).rate(), 0.5);
        assert_eq!(Wsola::new(5.0).rate(), 2.0);
    }
}
