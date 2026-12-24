//! The logic behind `pattie-cli measure frames`: WASAPI renders a running frame
//! number into a Speaker and the reader checks that every frame arrives once and
//! in order, and when the Device's clock says it plays against when WASAPI's
//! clock says it plays. Apart from the WASAPI plumbing, so it's tested alone.
//!
//! A frame number is 24 bits: the low 12 in channel 0, the high 12 in channel 1,
//! each as `(bits + 1) / 8192`, exact in float, so silence (0.0) never reads as a
//! number. A mono stream carries only the low 12 bits. Times are in 100 ns units.

#![forbid(unsafe_code)] // pure logic: the compiler guarantees no unsafe here

const SCALE: f32 = 8192.0;
const BITS: u32 = 12;
const MASK: u64 = (1 << BITS) - 1;

/// Writes frame number `n` into one interleaved frame (`frame.len()` channels).
pub fn encode(n: u64, frame: &mut [f32]) {
    frame.fill(0.0);
    if let Some(low) = frame.first_mut() {
        *low = ((n & MASK) + 1) as f32 / SCALE;
    }
    if let Some(high) = frame.get_mut(1) {
        *high = (((n >> BITS) & MASK) + 1) as f32 / SCALE;
    }
}

/// What one frame read back holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decoded {
    Silence,
    /// The frame number, modulo `modulus(channels)`.
    Number(u64),
    /// Neither: the samples were changed on the way (volume, an effect).
    Garbled,
}

/// How far frame numbers count before wrapping, for `channels` channels.
pub fn modulus(channels: usize) -> u64 {
    if channels >= 2 {
        1 << (2 * BITS)
    } else {
        1 << BITS
    }
}

fn field(sample: f32) -> Option<u64> {
    let scaled = sample * SCALE;
    let whole = scaled.round();
    if (scaled - whole).abs() > 0.01 || !(1.0..=(MASK + 1) as f32).contains(&whole) {
        return None;
    }
    Some(whole as u64 - 1)
}

pub fn decode(frame: &[f32]) -> Decoded {
    if frame.iter().all(|&s| s == 0.0) {
        return Decoded::Silence;
    }
    let low = frame.first().copied().and_then(field);
    let high = match frame.get(1) {
        None => Some(0),
        Some(&s) => field(s),
    };
    match (low, high) {
        (Some(low), Some(high)) => Decoded::Number(high << BITS | low),
        _ => Decoded::Garbled,
    }
}

/// Counts what a stream of read-back frames shows. Before the first number,
/// nothing counts: the stream starts with whatever the engine filled in.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Integrity {
    /// Frames that carried the number expected (the previous one plus one).
    pub in_order: u64,
    /// Places where the number jumped ahead, and the frames skipped in all.
    pub skips: u64,
    pub skipped_frames: u64,
    /// Places where the number went back or repeated, and the frames repeated.
    pub repeats: u64,
    pub repeated_frames: u64,
    /// Runs of silence between numbers, and their frames.
    pub silences: u64,
    pub silent_frames: u64,
    pub garbled_frames: u64,
}

pub struct Checker {
    modulus: u64,
    /// The last frame number seen, unwrapped.
    last: Option<u64>,
    pending_silence: u64,
    pub integrity: Integrity,
    /// Each skip (positive) or repeat (negative): the frame number expected
    /// there, and how far the one found was from it.
    pub breaks: Vec<(u64, i64)>,
}

impl Checker {
    pub fn new(channels: usize) -> Checker {
        Checker {
            modulus: modulus(channels),
            last: None,
            pending_silence: 0,
            integrity: Integrity::default(),
            breaks: Vec::new(),
        }
    }

    /// Takes one frame; returns its frame number, unwrapped, if it carried one.
    pub fn take(&mut self, frame: &[f32]) -> Option<u64> {
        let found = match decode(frame) {
            Decoded::Number(found) => found,
            Decoded::Silence => {
                if self.last.is_some() {
                    self.pending_silence += 1;
                }
                return None;
            }
            Decoded::Garbled => {
                if self.last.is_some() {
                    self.integrity.garbled_frames += 1;
                }
                return None;
            }
        };
        let i = &mut self.integrity;
        if self.pending_silence > 0 {
            i.silences += 1;
            i.silent_frames += self.pending_silence;
            self.pending_silence = 0;
        }
        let Some(last) = self.last else {
            self.last = Some(found);
            return self.last;
        };
        let expected = last + 1;
        // How far `found` is from `expected`, as the shortest signed step.
        let ahead = (found + self.modulus - expected % self.modulus) % self.modulus;
        let n = if ahead == 0 {
            i.in_order += 1;
            expected
        } else if ahead < self.modulus / 2 {
            i.skips += 1;
            i.skipped_frames += ahead;
            self.breaks.push((expected, ahead as i64));
            expected + ahead
        } else {
            let back = self.modulus - ahead;
            i.repeats += 1;
            i.repeated_frames += back;
            self.breaks.push((expected, -(back as i64)));
            expected.saturating_sub(back)
        };
        self.last = Some(n);
        Some(n)
    }
}

/// WASAPI's clock for the render stream: `frames` played as of `qpc_hns`.
#[derive(Clone, Copy, Debug)]
pub struct ClockSample {
    pub qpc_hns: u64,
    pub frames: u64,
}

/// One frame the reader got: its number, when the Device's clock says it plays,
/// and when the reader had it.
#[derive(Clone, Copy, Debug)]
pub struct Arrival {
    pub frame: u64,
    pub stamped_hns: u64,
    pub delivered_hns: u64,
}

/// When WASAPI's clock says `frame` plays: from the last clock sample taken at or
/// before `at_hns` (the first one if none was).
pub fn wasapi_play_hns(clock: &[ClockSample], frame: u64, at_hns: u64, rate: u64) -> Option<f64> {
    let after = clock.partition_point(|c| c.qpc_hns <= at_hns);
    let c = clock.get(after.saturating_sub(1))?;
    let frames = frame as f64 - c.frames as f64;
    Some(c.qpc_hns as f64 + frames * 10_000_000.0 / rate as f64)
}

/// Milliseconds each arrival's stamp, and its delivery, is from WASAPI's play
/// time for that frame (negative: before it).
pub fn offsets_ms(clock: &[ClockSample], arrivals: &[Arrival], rate: u64) -> (Vec<f64>, Vec<f64>) {
    let mut stamped = Vec::new();
    let mut delivered = Vec::new();
    for a in arrivals {
        if let Some(play) = wasapi_play_hns(clock, a.frame, a.delivered_hns, rate) {
            stamped.push((a.stamped_hns as f64 - play) / 10_000.0);
            delivered.push((a.delivered_hns as f64 - play) / 10_000.0);
        }
    }
    (stamped, delivered)
}

#[cfg(test)]
mod tests;
