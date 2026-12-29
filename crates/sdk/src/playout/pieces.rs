//! The Playout's queue of pushed pieces, and reusing the pieces the feeder
//! has emptied.

use super::piece::Piece;
use super::{Shared, State};
use std::collections::VecDeque;
use std::sync::{MutexGuard, PoisonError};

/// The audio waiting for the Ring (interleaved), oldest first, as one piece per
/// push. `push` copies its piece before taking the lock and only links it in
/// under it, so the feeder never waits behind a copy or a regrowth of the whole
/// queue (at 8 channels and 96 kHz a 10 s push into one buffer held the lock
/// for 30-40 ms, longer than the lead). A long push of bytes is converted here,
/// slice by slice, as the Ring takes it.
#[derive(Default)]
pub(super) struct Queue {
    pieces: VecDeque<Piece>,
    /// Of the front piece's ready samples, how many are taken.
    taken: usize,
    /// Samples waiting, in all pieces.
    len: usize,
    /// Pieces the feeder emptied, freed once it has let go of the lock.
    pub(super) spent: Vec<Piece>,
}

impl Queue {
    pub(super) fn len(&self) -> usize {
        self.len
    }

    pub(super) fn push(&mut self, piece: Piece) {
        if piece.len() > 0 {
            self.len += piece.len();
            self.pieces.push_back(piece);
        }
    }

    /// Moves the oldest `out.len()` samples (there must be that many waiting)
    /// into `out`.
    pub(super) fn take_to(&mut self, out: &mut [f32]) {
        let mut done = 0;
        while done < out.len()
            && let Some(front) = self.pieces.front_mut()
        {
            let ready = &front.samples[self.taken..];
            let n = ready.len().min(out.len() - done);
            out[done..done + n].copy_from_slice(&ready[..n]);
            self.taken += n;
            self.len -= n;
            done += n;
            if self.taken == front.samples.len() {
                self.taken = 0;
                if !front.convert_next() {
                    self.spent.extend(self.pieces.pop_front());
                }
            }
        }
    }

    /// Drops the newest `n` samples (there must be that many waiting). A piece
    /// emptied here goes the way of the others, in `take_to`: nothing is freed.
    pub(super) fn drop_newest(&mut self, mut n: usize) {
        self.len -= n;
        for piece in self.pieces.iter_mut().rev() {
            let cut = n.min(piece.len());
            piece.truncate(piece.len() - cut);
            n -= cut;
            if n == 0 {
                break;
            }
        }
    }

    /// The samples waiting and already converted, oldest first.
    #[cfg(test)]
    pub(super) fn iter(&self) -> impl Iterator<Item = &f32> {
        let skip = self.taken;
        self.pieces.iter().flat_map(|p| &p.samples).skip(skip)
    }

    /// Swaps the pieces emptied since the last call for `other`'s list, which
    /// has none: nothing is allocated or freed under the lock.
    pub(super) fn swap_spent(&mut self, other: &mut Queue) {
        std::mem::swap(&mut self.spent, &mut other.spent);
    }

    /// Drops everything, but keeps the room of its lists.
    pub(super) fn clear(&mut self) {
        self.pieces.clear();
        self.spent.clear();
        (self.taken, self.len) = (0, 0);
    }
}

impl Shared {
    /// An empty buffer with room for `len` samples, on the app's thread: a
    /// piece the feeder emptied if one fits (no allocation, and its pages are
    /// already in memory), else a new one: the smallest that fits without
    /// holding far more than asked. The others are freed here.
    pub(super) fn recycled(&self, len: usize) -> Vec<f32> {
        let fits = len..=2 * len.max(4_096);
        let mut spare = self.swap_emptied();
        let emptied = &mut spare.queue.spent;
        let best = (0..emptied.len())
            .filter(|&i| fits.contains(&emptied[i].samples.capacity()))
            .min_by_key(|&i| emptied[i].samples.capacity())
            .map(|i| emptied.swap_remove(i).samples);
        emptied.clear();
        drop(spare);
        let mut piece = best.unwrap_or_default();
        piece.clear();
        piece.reserve(len);
        piece
    }

    /// Frees the pieces the feeder has emptied, on the app's thread.
    pub(super) fn free_emptied(&self) {
        self.swap_emptied().queue.spent.clear();
    }

    /// Puts the pieces the feeder has emptied into the app's `spare`.
    fn swap_emptied(&self) -> MutexGuard<'_, State> {
        let mut spare = self.spare.lock().unwrap_or_else(PoisonError::into_inner);
        self.lock().queue.swap_spent(&mut spare.queue);
        spare
    }

    /// Puts everything queued, with its replies, into the app's `spare`, and
    /// returns it with how much of the Ring the system had taken then.
    pub(super) fn swap_all(&self) -> (MutexGuard<'_, State>, u64) {
        let mut spare = self.spare.lock().unwrap_or_else(PoisonError::into_inner);
        let mut state = self.lock();
        std::mem::swap(&mut *state, &mut *spare);
        let taken = self.inner.ring.taken();
        drop(state);
        (spare, taken)
    }
}
