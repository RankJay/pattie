//! The Playout's queue of pushed pieces, and reusing the pieces the feeder
//! has emptied.

use super::Shared;
use std::collections::VecDeque;

/// The audio waiting for the Ring (interleaved), oldest first, as one piece per
/// push. `push` copies its piece before taking the lock and only links it in
/// under it, so the feeder never waits behind a copy or a regrowth of the whole
/// queue (at 8 channels and 96 kHz a 10 s push into one buffer held the lock
/// for 30-40 ms, longer than the lead).
#[derive(Default)]
pub(super) struct Queue {
    pieces: VecDeque<Vec<f32>>,
    /// Samples of the front piece already taken.
    taken: usize,
    /// Samples waiting, in all pieces.
    len: usize,
    /// Pieces the feeder emptied, freed once it has let go of the lock.
    spent: Vec<Vec<f32>>,
}

impl Queue {
    pub(super) fn len(&self) -> usize {
        self.len
    }

    pub(super) fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub(super) fn push(&mut self, piece: Vec<f32>) {
        if !piece.is_empty() {
            self.len += piece.len();
            self.pieces.push_back(piece);
        }
    }

    /// Moves the oldest `out.len()` samples (there must be that many waiting)
    /// into `out`.
    pub(super) fn take_to(&mut self, out: &mut [f32]) {
        let mut done = 0;
        while done < out.len()
            && let Some(front) = self.pieces.front()
        {
            let n = (front.len() - self.taken).min(out.len() - done);
            out[done..done + n].copy_from_slice(&front[self.taken..self.taken + n]);
            self.taken += n;
            self.len -= n;
            done += n;
            if self.taken == front.len() {
                self.spent.extend(self.pieces.pop_front());
                self.taken = 0;
            }
        }
    }

    /// The samples waiting, oldest first.
    #[cfg(test)]
    pub(super) fn iter(&self) -> impl Iterator<Item = &f32> {
        let skip = self.taken;
        self.pieces.iter().flatten().skip(skip)
    }

    /// The pieces emptied since the last call, to free outside the lock.
    pub(super) fn take_spent(&mut self) -> Vec<Vec<f32>> {
        std::mem::take(&mut self.spent)
    }

    /// Empties the queue; returns its pieces, to free outside the lock.
    pub(super) fn clear(&mut self) -> Vec<Vec<f32>> {
        let mut all = self.take_spent();
        all.extend(self.pieces.drain(..));
        self.taken = 0;
        self.len = 0;
        all
    }
}

impl Shared {
    /// An empty buffer with room for `len` samples, on the app's thread: a
    /// piece the feeder emptied if one fits without holding far more than
    /// asked (no allocation, and its pages are already in memory), else a new
    /// one. The other emptied pieces are freed here, outside the lock.
    pub(super) fn recycled(&self, len: usize) -> Vec<f32> {
        let spent = self.lock().queue.take_spent();
        let mut best: Option<Vec<f32>> = None;
        for piece in spent {
            let fits = piece.capacity() >= len && piece.capacity() <= 2 * len.max(4_096);
            if fits
                && best
                    .as_ref()
                    .is_none_or(|b| piece.capacity() < b.capacity())
            {
                best = Some(piece);
            }
        }
        let mut piece = best.unwrap_or_default();
        piece.clear();
        piece.reserve(len);
        piece
    }
}
