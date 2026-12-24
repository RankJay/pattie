//! The variable-ratio resampler behind drift compensation (ADR 0022): the
//! Device's rate in and out, consuming input a few ppm faster or slower than it
//! produces output, as the drift controller asks. Output-driven: the feeder asks
//! for exactly the frames it needs, and it takes whatever input that costs.
//! Interleaved frames of any channel count, every channel at the same position
//! with the same filter (ADR 0023): in lockstep, each exactly as it would be
//! alone.

use std::collections::VecDeque;

mod table;

use table::table;

/// Taps on each side of an output's position: 32 in all.
const HALF: usize = 16;
/// One input sample, in the position's fixed point.
const ONE: u64 = 1 << 32;
/// The largest correction: far beyond any crystal's drift (tens of ppm).
pub(crate) const MAX_PPM: f64 = 1_000.0;

/// Output `n` sits at an input position that advances by `step` per output
/// (`ONE` at zero correction). It's computed from the 32 inputs around it with a
/// Kaiser-windowed sinc at the position's fraction, so state is just those
/// inputs and the fraction: the same output however the requests are split.
pub(crate) struct AdaptiveResampler {
    /// The filter's rows, by fraction (`table`).
    table: &'static [f64],
    /// Samples in each frame.
    channels: usize,
    /// The input frames around the next output, interleaved, from sample
    /// `start` on: it sits between those frames `HALF - 1` and `HALF`, at
    /// `frac`. One contiguous run, so each output reads its 32 frames as a
    /// plain slice; spent frames are dropped from the front once a pull.
    window: Vec<f32>,
    /// Where the live frames begin in `window`.
    start: usize,
    /// One sum per channel, kept to avoid an allocation per pull.
    sums: Vec<f64>,
    frac: u64,
    step: u64,
}

impl AdaptiveResampler {
    /// For frames of `channels` samples (at least 1).
    pub(crate) fn new(channels: usize) -> AdaptiveResampler {
        let channels = channels.max(1);
        AdaptiveResampler {
            table: table(),
            channels,
            // Silence before the first input, so output 0 is input 0.
            window: vec![0.0; (HALF - 1) * channels],
            start: 0,
            sums: vec![0.0; channels],
            frac: 0,
            step: ONE,
        }
    }

    /// Consumes input `ppm` parts per million faster (positive) or slower than
    /// it produces output, within ±`MAX_PPM`, from the next output on.
    pub(crate) fn set_ppm(&mut self, ppm: f64) {
        let ratio = 1.0 + ppm.clamp(-MAX_PPM, MAX_PPM) / 1e6;
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "ratio is within 1 ± 0.001, so the step is near 2^32: positive, in range"
        )]
        let step = (ratio * ONE as f64).round() as u64;
        self.step = step;
    }

    /// Up to `n` output frames (interleaved), taking input frames from the front
    /// of `input` as they need them; fewer if `input` runs out of whole frames
    /// first (a frame still missing samples stays in `input`).
    #[cfg(test)]
    pub(crate) fn pull(&mut self, input: &mut VecDeque<f32>, n: usize) -> Vec<f32> {
        let mut out = Vec::with_capacity(n * self.channels);
        self.pull_into(input, n, &mut out);
        out
    }

    /// As `pull`, appending to `out`: no allocation once `out` has grown.
    pub(crate) fn pull_into(&mut self, input: &mut VecDeque<f32>, n: usize, out: &mut Vec<f32>) {
        const TAPS: usize = 2 * HALF;
        let channels = self.channels;
        let span = TAPS * channels;
        let mut coefficients = [0.0f64; TAPS];
        let mut sums = std::mem::take(&mut self.sums);
        let end = out.len() + n * channels;
        self.take_in(input, n);
        while out.len() < end && self.window.len() - self.start >= span {
            // The two tabulated rows around the fraction, and the weight between:
            // one filter for every channel of this frame.
            let p = usize::try_from(self.frac >> 24).unwrap_or(0);
            let weight = (self.frac & 0xFF_FFFF) as f64 / f64::from(1u32 << 24);
            let (lower, upper) = (&self.table[p * TAPS..], &self.table[(p + 1) * TAPS..]);
            for (k, coefficient) in coefficients.iter_mut().enumerate() {
                *coefficient = lower[k] + (upper[k] - lower[k]) * weight;
            }
            let frames = &self.window[self.start..self.start + span];
            // Each channel's sum runs over the taps in the same order as alone;
            // a fixed channel count keeps every sum in a register.
            match channels {
                1 => out.extend(dot::<1>(frames, &coefficients)),
                2 => out.extend(dot::<2>(frames, &coefficients)),
                4 => out.extend(dot::<4>(frames, &coefficients)),
                6 => out.extend(dot::<6>(frames, &coefficients)),
                8 => out.extend(dot::<8>(frames, &coefficients)),
                _ => {
                    sums.fill(0.0);
                    for (frame, &coefficient) in frames.chunks_exact(channels).zip(&coefficients) {
                        for (sum, &x) in sums.iter_mut().zip(frame) {
                            *sum += f64::from(x) * coefficient;
                        }
                    }
                    #[expect(clippy::cast_possible_truncation, reason = "samples are f32")]
                    out.extend(sums.iter().map(|&sum| sum as f32));
                }
            }
            // Advance: whole input frames leave the window's front.
            self.frac += self.step;
            let frames = usize::try_from(self.frac >> 32).unwrap_or(0);
            self.start += frames * channels;
            self.frac &= ONE - 1;
        }
        self.sums = sums;
    }

    /// Moves the frames the next `n` outputs need from `input` into the window,
    /// as far as `input` has them: in one go, not a frame per output, and no
    /// more, as what stays in `input` is the latency the controller measures.
    fn take_in(&mut self, input: &mut VecDeque<f32>, n: usize) {
        if n == 0 {
            return;
        }
        self.window.drain(..self.start);
        self.start = 0;
        let last = (self.frac + (n as u64 - 1) * self.step) >> 32;
        let needed = (2 * HALF + usize::try_from(last).unwrap_or(0)) * self.channels;
        let whole = input.len() / self.channels * self.channels;
        let take = needed.saturating_sub(self.window.len()).min(whole);
        let (front, back) = input.as_slices();
        let head = take.min(front.len());
        self.window.extend_from_slice(&front[..head]);
        self.window.extend_from_slice(&back[..take - head]);
        input.drain(..take);
    }
}

/// One output frame of `C` channels: each channel's taps summed oldest first.
#[inline(always)]
fn dot<const C: usize>(frames: &[f32], coefficients: &[f64]) -> [f32; C] {
    let mut sums = [0.0f64; C];
    for (frame, &coefficient) in frames.chunks_exact(C).zip(coefficients) {
        for c in 0..C {
            sums[c] += f64::from(frame[c]) * coefficient;
        }
    }
    #[expect(clippy::cast_possible_truncation, reason = "samples are f32")]
    sums.map(|sum| sum as f32)
}

#[cfg(test)]
mod tests;
