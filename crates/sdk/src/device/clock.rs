//! The Device clock: where the system's side was at its latest pass.

use super::*;

/// Where the system's side of a Device was at a moment (ADR 0022): its counter
/// had reached `frames` (a Microphone: frames taken; a Speaker: frames played to
/// it) at `at`, the end of the system's latest pass over the Ring. Frames are
/// positions in the app's audio: silence the system played because a
/// Microphone's Ring ran dry (Gap) isn't counted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClockPoint {
    /// The system's frame count at `at`.
    pub frames: u64,
    /// When the pass ran.
    pub at: Instant,
}

/// What [`Reader::read_timed`] read: how many frames, and when the first of them
/// was played to the Speaker (`None` if none were read, or before the system's
/// first pass).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimedRead {
    /// Frames read.
    pub frames: usize,
    /// When the system played the first of them. Counting on from it is right up
    /// to the first Overflow within the read: the frames after one were played
    /// later than that, by as long as it lasted.
    pub first_at: Option<Instant>,
}

/// The time of frame `position`, from the clock pair `(frames, at)` at the
/// Device's nominal `rate`: while the stream runs, the pair is at most one pass
/// old, too recent for drift to show.
pub(super) fn time_of(position: u64, clock: ClockPoint, rate: u32) -> Instant {
    let rate = u64::from(rate);
    // Whole seconds and the rest: nanoseconds alone overflow after days, which is
    // how old a frame can be in a Speaker nobody read.
    let span = |frames: u64| {
        Duration::from_secs(frames / rate)
            + Duration::from_nanos(frames % rate * 1_000_000_000 / rate)
    };
    if position >= clock.frames {
        clock.at + span(position - clock.frames)
    } else {
        clock
            .at
            .checked_sub(span(clock.frames - position))
            .unwrap_or(clock.at)
    }
}

impl Inner {
    pub(super) fn clock(&self) -> Option<ClockPoint> {
        let (frames, ns) = self.ring.clock(self.kind == Kind::Microphone)?;
        Some(ClockPoint {
            frames,
            at: crate::os::clock::to_instant(ns),
        })
    }

    /// See [`Writer::next_play_time`].
    pub(super) fn next_play_time(&self) -> Option<Instant> {
        let next = time_of(self.ring.written(), self.clock()?, self.format.rate);
        // A recording that stopped leaves the clock at its last pass.
        Some(next.max(Instant::now()))
    }
}

impl Device {
    /// Where the system was at its latest pass over this Device's Ring: the
    /// device's clock. `None` until its stream has run once.
    pub fn clock(&self) -> Option<ClockPoint> {
        self.inner.clock()
    }

    /// A Microphone's [`Writer::next_play_time`], without needing the Writer: when
    /// the system will take the next frame written. From the same two counters,
    /// so a binding can read it while another thread's write waits. `None` before
    /// the system's first pass.
    pub fn next_play_time(&self) -> Option<Instant> {
        self.inner.next_play_time()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_played_days_ago_has_the_right_time() {
        const DAY: Duration = Duration::from_secs(86_400);
        // Ahead of now: an Instant can't go back past the PC's start.
        let at = Instant::now() + 40 * DAY;

        for rate in RATES {
            let frames = 30 * 86_400 * u64::from(rate);
            let clock = ClockPoint { frames, at };
            assert_eq!(time_of(0, clock, rate), at - 30 * DAY);
            assert_eq!(time_of(2 * frames, clock, rate), at + 30 * DAY);
        }
    }
}
