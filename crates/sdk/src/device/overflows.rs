//! Where a Speaker's Overflows lie: what the system played while the Ring was full
//! is dropped and counted, but has no position in the Ring, so the frames on either
//! side of an Overflow are further apart in time than in the Ring.

#![forbid(unsafe_code)] // pure logic: the compiler guarantees no unsafe here

use std::collections::VecDeque;

/// The Overflows the app has still to read past, and the count before those.
#[derive(Debug, Default)]
pub(crate) struct Overflows {
    /// Each one ahead, oldest first: the position of the first frame after it, and
    /// the Overflow counter there.
    ahead: VecDeque<(u64, u64)>,
    /// The Overflow counter at the first frame of the latest read.
    behind: u64,
    /// The Overflow counter at the latest read.
    seen: u64,
}

impl Overflows {
    /// Shown each read, right after it: it began at position `first`, of a Ring
    /// of `capacity` frames, whose Overflow counter is now `counter`. A Ring
    /// drops only when full, and the reader stood at `first` since the read
    /// before, so whatever is new was dropped `capacity` frames past `first`. (A
    /// pass running during the read may be placed one read too late.)
    pub(crate) fn see(&mut self, first: u64, capacity: u64, counter: u64) {
        if counter != self.seen {
            self.seen = counter;
            let after = first + capacity;
            match self.ahead.back_mut() {
                // Nothing was taken since the last look: the same one, longer.
                Some((at, count)) if *at == after => *count = counter,
                _ => self.ahead.push_back((after, counter)),
            }
        }
        while let Some(&(at, count)) = self.ahead.front()
            && at <= first
        {
            self.behind = count;
            self.ahead.pop_front();
        }
    }

    /// Frames dropped since the first one of the latest read was played, the
    /// Overflow counter now at `counter`.
    pub(crate) fn since_first(&self, counter: u64) -> u64 {
        counter - self.behind
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CAPACITY: u64 = 256;

    /// A Ring as both sides see it. `played` is the truth `Overflows` has to work
    /// out: when each frame kept was played, in frames since the start.
    #[derive(Default)]
    struct Model {
        played: Vec<u64>,
        now: u64,
        read: u64,
        overflow: u64,
        overflows: Overflows,
    }

    impl Model {
        /// The system plays `frames`: what fits is kept, the rest dropped.
        fn pass(&mut self, frames: u64) {
            for _ in 0..frames {
                if self.played.len() as u64 - self.read < CAPACITY {
                    self.played.push(self.now);
                } else {
                    self.overflow += 1;
                }
                self.now += 1;
            }
        }

        /// The app reads up to `frames`; checks the first one's time, if any.
        fn read(&mut self, frames: u64) {
            let first = self.read;
            let written = self.played.len() as u64;
            self.read = written.min(first + frames);
            self.overflows.see(first, CAPACITY, self.overflow);
            if self.read > first {
                let ago = written - first + self.overflows.since_first(self.overflow);
                let index = usize::try_from(first).unwrap();
                assert_eq!(self.now - ago, self.played[index], "frame {first}");
            }
        }
    }

    #[test]
    fn a_reader_that_keeps_falling_behind_still_knows_when_each_read_was_played() {
        let mut model = Model::default();
        let mut random = 1u64;
        let mut below = |limit: u64| {
            random = random
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            (random >> 33) % limit
        };

        for round in 0..20_000 {
            model.pass(below(100));
            // Slow for a while (the Ring fills up, with many Overflows), then catching up.
            let slow = round / 100 % 2 == 0;
            model.read(below(if slow { 60 } else { 300 }));
        }

        assert!(model.overflow > 100_000, "{} dropped", model.overflow);
        assert!(model.read > 500_000, "{} read", model.read);
    }

    #[test]
    fn reads_that_take_nothing_keep_one_record_of_a_growing_overflow() {
        let mut model = Model::default();

        for _ in 0..1_000 {
            model.pass(CAPACITY);
            model.read(0);
        }

        assert_eq!(model.overflows.ahead.len(), 1);
        model.read(1);
    }
}
