//! Changes how fast speech plays without changing its pitch.
//!
//! WSOLA: the output is made of 30 ms windows of the input, each overlapping
//! the one before by half. The windows are taken from further apart in the
//! input than they are laid down (to play faster) or closer together (to play
//! slower). Each is nudged by up to 10 ms to where it lines up best with what
//! would have come next, so that the waveforms add instead of cancelling.
//!
//! At normal speed the output is the input, sample for sample.

use std::f64::consts::PI;

use librespot_playback::{NUM_CHANNELS, SAMPLE_RATE};

const CHANNELS: usize = NUM_CHANNELS as usize;

/// Frames each window lays down: half of its 30 ms.
const HOP: usize = SAMPLE_RATE as usize * 15 / 1_000;

/// How far a window may move to line up: 10 ms either way.
const SEARCH: usize = SAMPLE_RATE as usize / 100;

/// The slowest and fastest speeds, in percent.
pub const SPEED_RANGE: std::ops::RangeInclusive<u32> = 50..=300;

#[derive(Default)]
pub struct Stretcher {
    /// Interleaved input not yet used up.
    input: Vec<f64>,
    /// The same, mixed to one channel, for lining windows up.
    mono: Vec<f64>,
    /// Where the next window would start if nothing nudged it, in frames.
    position: f64,
    /// Where the input goes on from the last window laid down.
    continuation: Option<usize>,
}

impl Stretcher {
    /// Frames of input taken in and not yet heard in any output.
    pub fn pending(&self) -> usize {
        self.mono
            .len()
            .saturating_sub(self.continuation.unwrap_or(0).max(self.position as usize))
    }

    pub fn is_empty(&self) -> bool {
        self.mono.is_empty()
    }

    pub fn reset(&mut self) {
        self.input.clear();
        self.mono.clear();
        self.position = 0.0;
        self.continuation = None;
    }

    /// Takes in `samples` and appends what can be made at `percent` of normal
    /// speed to `out`.
    pub fn process(&mut self, samples: &[f64], percent: u32, out: &mut Vec<f64>) {
        let speed = f64::from(percent.clamp(*SPEED_RANGE.start(), *SPEED_RANGE.end())) / 100.0;
        self.input.extend_from_slice(samples);
        self.mono.extend(
            samples
                .as_chunks::<CHANNELS>()
                .0
                .iter()
                .map(|frame| frame.iter().sum::<f64>() / CHANNELS as f64),
        );
        loop {
            let ideal = self.position.round() as usize;
            let needed = (ideal + SEARCH + 2 * HOP).max(self.continuation.unwrap_or(0) + HOP);
            if self.mono.len() < needed {
                break;
            }
            let start = self.line_up(ideal);
            match self.continuation {
                None => out.extend_from_slice(&self.input[start * CHANNELS..][..HOP * CHANNELS]),
                Some(tail) => {
                    for index in 0..HOP {
                        let rise = 0.5 - 0.5 * (PI * index as f64 / HOP as f64).cos();
                        for channel in 0..CHANNELS {
                            let old = self.input[(tail + index) * CHANNELS + channel];
                            let new = self.input[(start + index) * CHANNELS + channel];
                            out.push(old + (new - old) * rise);
                        }
                    }
                }
            }
            self.continuation = Some(start + HOP);
            self.position += HOP as f64 * speed;
            self.discard();
        }
    }

    /// Appends the input not yet heard and forgets it: the way back to normal
    /// speed, and to the end of an episode.
    pub fn flush(&mut self, out: &mut Vec<f64>) {
        let from = self.continuation.unwrap_or(0).min(self.mono.len());
        out.extend_from_slice(&self.input[from * CHANNELS..]);
        self.reset();
    }

    /// The window start near `ideal` that best matches the continuation.
    fn line_up(&self, ideal: usize) -> usize {
        let Some(tail) = self.continuation else {
            return ideal;
        };
        let wanted = &self.mono[tail..tail + HOP];
        let score = |start: usize| {
            let (mut dot, mut energy) = (0.0, 1e-12);
            for (a, b) in wanted.iter().zip(&self.mono[start..start + HOP]) {
                dot += a * b;
                energy += b * b;
            }
            dot / energy.sqrt()
        };
        // The continuation itself wins when it is within reach, so normal
        // speed and silence pass unchanged.
        let range = ideal.saturating_sub(SEARCH)..=ideal + SEARCH;
        let mut best = if range.contains(&tail) { tail } else { ideal };
        let mut best_score = score(best);
        for start in range {
            let candidate = score(start);
            if candidate > best_score + 1e-9 {
                (best, best_score) = (start, candidate);
            }
        }
        best
    }

    /// Drops the input no window can reach any more.
    fn discard(&mut self) {
        let reach = (self.position as usize).saturating_sub(SEARCH + 1);
        let done = reach
            .min(self.continuation.unwrap_or(0))
            .min(self.mono.len());
        self.mono.drain(..done);
        self.input.drain(..done * CHANNELS);
        self.position -= done as f64;
        if let Some(continuation) = &mut self.continuation {
            *continuation -= done;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: usize = SAMPLE_RATE as usize;

    fn sine(hz: f64, frames: usize) -> Vec<f64> {
        (0..frames)
            .flat_map(|n| {
                let value = 0.5 * (2.0 * PI * hz * n as f64 / RATE as f64).sin();
                [value; CHANNELS]
            })
            .collect()
    }

    fn run(input: &[f64], percent: u32, chunk: usize) -> Vec<f64> {
        let mut stretcher = Stretcher::default();
        let mut out = Vec::new();
        for chunk in input.chunks(chunk * CHANNELS) {
            stretcher.process(chunk, percent, &mut out);
        }
        out
    }

    fn left(samples: &[f64]) -> Vec<f64> {
        samples.iter().step_by(CHANNELS).copied().collect()
    }

    #[test]
    fn normal_speed_changes_nothing() {
        let input = sine(220.0, RATE);
        let out = run(&input, 100, 512);
        assert!(out.len() > (RATE - 3 * HOP) * CHANNELS);
        assert!(out.iter().zip(&input).all(|(a, b)| (a - b).abs() < 1e-12));
    }

    #[test]
    fn speed_changes_the_length_and_keeps_pitch_and_level() {
        for hz in [130.0, 440.0, 1_200.0] {
            for percent in [50, 80, 125, 150, 200, 300] {
                let input = sine(hz, 2 * RATE);
                let out = left(&run(&input, percent, 733));
                let expected = 2 * RATE * 100 / percent as usize;
                assert!(
                    out.len().abs_diff(expected) < RATE / 10,
                    "{hz} Hz at {percent}%: {} frames for {expected}",
                    out.len()
                );
                let crossings = out
                    .windows(2)
                    .filter(|pair| pair[0] < 0.0 && pair[1] >= 0.0)
                    .count();
                let pitch = crossings as f64 / (out.len() as f64 / RATE as f64);
                assert!(
                    (pitch / hz - 1.0).abs() < 0.02,
                    "{hz} Hz at {percent}% came out at {pitch} Hz"
                );
                let rms = (out.iter().map(|s| s * s).sum::<f64>() / out.len() as f64).sqrt();
                let level = rms / (0.5 / 2f64.sqrt());
                assert!(
                    (0.93..=1.01).contains(&level),
                    "{hz} Hz at {percent}%: level {level}"
                );
                // No clicks: no step much steeper than the sine's own.
                let steepest = 0.5 * 2.0 * PI * hz / RATE as f64;
                assert!(
                    out.windows(2)
                        .all(|pair| (pair[1] - pair[0]).abs() < steepest * 1.6),
                    "{hz} Hz at {percent}% has a jump"
                );
            }
        }
    }

    #[test]
    fn packet_sizes_make_no_difference() {
        let input = sine(330.0, RATE);
        assert_eq!(run(&input, 170, 128), run(&input, 170, 4_096));
    }

    #[test]
    fn going_back_to_normal_speed_loses_nothing_it_had_not_passed() {
        let input = sine(220.0, RATE);
        let mut stretcher = Stretcher::default();
        let mut out = Vec::new();
        stretcher.process(&input, 100, &mut out);
        assert!(stretcher.pending() > 0);
        stretcher.flush(&mut out);
        assert!(stretcher.is_empty());
        assert_eq!(out.len(), input.len());
    }

    #[test]
    fn what_is_held_back_stays_short() {
        let input = sine(220.0, RATE);
        for percent in [50, 300] {
            let mut stretcher = Stretcher::default();
            let mut out = Vec::new();
            for chunk in input.chunks(512 * CHANNELS) {
                stretcher.process(chunk, percent, &mut out);
                assert!(stretcher.pending() < RATE / 10, "{}", stretcher.pending());
            }
        }
    }
}
