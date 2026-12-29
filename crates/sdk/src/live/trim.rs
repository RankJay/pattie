//! Dropping the oldest audio when more is waiting than the latency allows.

use super::State;

impl State {
    /// Drops the oldest whole frames of the queue, then of `incoming` (about to
    /// follow it), down to the target, counting them. Returns the rest of
    /// `incoming`.
    pub(super) fn trim_to_target<'a>(&mut self, incoming: &'a [f32]) -> &'a [f32] {
        let frames = (self.queue.len() + incoming.len()) / self.channels;
        let excess = frames.saturating_sub(self.target);
        let samples = excess * self.channels;
        let from_queue = samples.min(self.queue.len());
        self.queue.drain(..from_queue);
        self.dropped += excess as u64;
        &incoming[samples - from_queue..]
    }
}
