//! Moving audio through the Ring: the app's write (Microphone) and read (Speaker).

use super::RingMemory;
use std::sync::atomic::Ordering;

impl RingMemory {
    /// The Microphone side: appends what fits of `samples` (interleaved, whole
    /// frames) for the driver to read, never overwriting unread audio; the rest is
    /// dropped and counted as Overflow. Returns frames accepted.
    pub(crate) fn write(&self, samples: &[f32]) -> usize {
        let (write, read, overflow) = (
            self.write_frames(),
            self.read_frames(),
            self.overflow_frames(),
        );
        let capacity = self.capacity();
        let start = write.load(Ordering::Relaxed); // only this side stores it
        let unread = start
            .saturating_sub(read.load(Ordering::Acquire))
            .min(capacity);
        let room = usize::try_from(capacity - unread).unwrap_or(usize::MAX);
        let channels = self.channels();
        debug_assert_eq!(samples.len() % channels, 0, "callers pass whole frames");
        let frames = samples.len() / channels;
        let accepted = frames.min(room);

        let mut from = 0;
        for (at, len) in self.runs(start, accepted) {
            let src = &samples[from..from + len];
            // SAFETY: `runs` keeps `at..at + len` inside the frames area, and
            // this side alone writes the unread-free frames it was given; the
            // app's slice can't overlap the Ring's memory.
            unsafe { std::ptr::copy_nonoverlapping(src.as_ptr(), self.frame(at), len) };
            from += len;
        }
        let dropped = (frames - accepted) as u64;
        // Only this side stores Overflow, so a load and store can't lose a count.
        overflow.store(
            overflow.load(Ordering::Relaxed) + dropped,
            Ordering::Release,
        );
        write.store(start + accepted as u64, Ordering::Release);
        accepted
    }

    /// The Microphone side, with no buffer of the caller's in between: `fill`
    /// writes the samples of up to `frames` frames straight into the Ring's free
    /// space, which it is handed as at most two runs in order (each whole
    /// frames, every sample to be written), then they are published as `write`
    /// does. What doesn't fit is counted as Overflow, and `fill` never sees it.
    /// Returns frames accepted.
    pub(crate) fn write_in_place(&self, frames: usize, mut fill: impl FnMut(&mut [f32])) -> usize {
        let (write, read, overflow) = (
            self.write_frames(),
            self.read_frames(),
            self.overflow_frames(),
        );
        let capacity = self.capacity();
        let start = write.load(Ordering::Relaxed); // only this side stores it
        let unread = start
            .saturating_sub(read.load(Ordering::Acquire))
            .min(capacity);
        let room = usize::try_from(capacity - unread).unwrap_or(usize::MAX);
        let accepted = frames.min(room);
        for (at, len) in self.runs(start, accepted) {
            if len > 0 {
                // SAFETY: `runs` keeps `at..at + len` inside the frames area, past
                // the write counter and within the room the acquired read counter
                // allows, so the reading side doesn't touch these samples until
                // the store below publishes them, and nothing else refers to them.
                let run = unsafe { std::slice::from_raw_parts_mut(self.frame(at), len) };
                fill(run);
            }
        }
        let dropped = (frames - accepted) as u64;
        overflow.store(
            overflow.load(Ordering::Relaxed) + dropped,
            Ordering::Release,
        );
        write.store(start + accepted as u64, Ordering::Release);
        accepted
    }

    /// The Speaker side: takes the whole frames that fit in `out` (interleaved)
    /// of what the driver has played; returns how many frames.
    pub(crate) fn read(&self, out: &mut [f32]) -> usize {
        let (write, read) = (self.write_frames(), self.read_frames());
        let capacity = self.capacity();
        let start = read.load(Ordering::Relaxed); // only this side stores it
        let available = write
            .load(Ordering::Acquire)
            .saturating_sub(start)
            .min(capacity);
        let channels = self.channels();
        let count = (out.len() / channels).min(usize::try_from(available).unwrap_or(usize::MAX));

        let mut to = 0;
        for (at, len) in self.runs(start, count) {
            let dst = &mut out[to..to + len];
            // SAFETY: `runs` keeps `at..at + len` inside the frames area, at
            // frames the driver has published (below the write counter read
            // above); `out` is the app's own and can't overlap the Ring.
            unsafe { std::ptr::copy_nonoverlapping(self.frame(at), dst.as_mut_ptr(), len) };
            to += len;
        }
        read.store(start + count as u64, Ordering::Release);
        count
    }
}
