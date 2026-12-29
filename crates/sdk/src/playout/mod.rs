//! A voice agent's microphone output (ADR 0020): audio pushed at any speed waits
//! in a queue in the app's memory, and a feeder moves it into the Ring at the
//! system's pace, never more than the Backend's lead ahead. `interrupt` empties the
//! queue at once and reports how much of the current reply the system took, which
//! is what a model needs to forget the words nobody heard (OpenAI Realtime's
//! `audio_end_ms`).
//!
//! Where a reply begins and ends is the app's to say: audio pushed with a reply
//! key (`push_reply`, OpenAI's `item_id`) belongs to that reply, whatever the
//! timing, so a network stall never splits a reply and two replies never merge.
//! Without a key the Playout guesses from timing: a reply ends once all of it has
//! played.

use crate::Error;
use crate::device::{Inner, Kind};
use crate::os::pro_audio::ProAudio;
use crate::{AudioFormat, Converter};
use std::collections::VecDeque;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Instant;

mod piece;
mod pieces;
mod queue;

use pieces::Queue;

/// The most audio the queue holds: 10 minutes. Only a runaway producer reaches
/// it; `push` then accepts no more.
const QUEUE_SECONDS: usize = 600;

/// The longest `push_bytes` converted at once, in milliseconds of audio: a model's
/// usual delta. The feeder converts a longer one as the Ring takes it, so a reply
/// pushed whole doesn't hold up the app's thread (often an event loop).
const AT_ONCE_MS: usize = 100;

/// What a voice agent pushes and interrupts. See [`crate::Device::playout`].
pub struct Playout {
    shared: Arc<Shared>,
    input: Mutex<Input>,
    /// The thread that tops the Ring up each time the system's side rings the
    /// Device's doorbell; `None` for the tests' hand-driven playouts.
    feeder: Option<JoinHandle<()>>,
}

/// What takes the bytes `push_bytes` is given.
struct Input {
    /// Converts them (the playout's input format) to the Device's own format
    /// (float at its rate and channels), keeping its state from one push to the
    /// next. After a push the feeder converts later, it's already where that
    /// conversion will end.
    converter: Converter,
    /// The key of the reply the last bytes were for.
    reply: Option<String>,
}

/// What the feeder and the app share.
struct Shared {
    inner: Arc<Inner>,
    state: Mutex<State>,
    /// The app's side swaps it, or a list of it, for `state`'s: empty between
    /// calls, only room. Locked before `state`, never by the feeder.
    spare: Mutex<State>,
    /// Notified after each feeding pass, for `wait_idle`: the feeder is the
    /// doorbell's one waiter.
    progress: Condvar,
    /// Set when the playout is dropped: the feeder stops.
    stop: AtomicBool,
}

#[derive(Default)]
struct State {
    queue: Queue,
    /// The replies pushed and not yet played out, oldest first: usually one,
    /// more where the app pushes a reply's audio before the last one has played.
    /// The last keyed reply stays after it has played, until another reply
    /// starts or an interrupt, so a reply whose producer stalled goes on.
    replies: VecDeque<Reply>,
}

/// One reply: its key, if the app gave one; where its audio went in the Ring,
/// one `(position, frames)` piece per run of passes with no silence between, so
/// silence never counts as heard; and its samples still in the queue.
struct Reply {
    key: Option<String>,
    pieces: Vec<(u64, u64)>,
    queued: usize,
}

impl Reply {
    fn new(key: Option<&str>) -> Reply {
        Reply {
            key: key.map(str::to_owned),
            pieces: Vec::new(),
            queued: 0,
        }
    }

    /// The next `frames` of it went into the Ring at `at`: the last piece grows,
    /// unless silence came between. One piece a pass would grow without end in a
    /// reply that never pauses (8 MB an hour).
    fn place(&mut self, at: u64, frames: u64) {
        match self.pieces.last_mut() {
            Some((start, length)) if *start + *length == at => *length += frames,
            _ => self.pieces.push((at, frames)),
        }
    }

    /// Frames of this reply the system has taken, its read counter at `taken`.
    fn heard(&self, taken: u64) -> u64 {
        self.pieces
            .iter()
            .map(|&(at, frames)| taken.saturating_sub(at).min(frames))
            .sum()
    }

    /// The Ring position just past the reply's last frame so far.
    fn end(&self) -> u64 {
        self.pieces.last().map_or(0, |&(at, frames)| at + frames)
    }

    /// Nothing of it queued, and the system has taken all of it.
    fn played(&self, taken: u64) -> bool {
        self.queued == 0 && taken >= self.end()
    }
}

/// What `Playout::interrupt` cut: the reply listeners were hearing and how much
/// of it the system had taken, and how much was dropped from the queue. At most
/// the lead (about 20 ms on Windows) was already in the Ring and still plays.
///
/// The reply reported is the oldest one not yet all taken; where every reply
/// pushed has played, the last one (all of it heard).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Interrupted {
    /// The key of that reply, as given to `push_reply`; `None` for audio pushed
    /// without one, or when nothing was pushed since the last interrupt.
    pub reply: Option<String>,
    /// Frames of that reply the system took, at the Device's rate. Frames the
    /// driver skipped as stale when a recording started (ADR 0014) count as taken.
    pub heard_frames: u64,
    /// Frames dropped before they reached the Ring, of every reply queued.
    pub discarded_frames: u64,
    /// The Device's rate, for `heard_ms`.
    rate: u32,
}

impl Interrupted {
    /// `heard_frames` in whole milliseconds, as OpenAI Realtime's
    /// `conversation.item.truncate` takes it (`audio_end_ms`).
    pub fn heard_ms(&self) -> u64 {
        self.heard_frames * 1_000 / u64::from(self.rate)
    }
}

impl fmt::Debug for Playout {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Playout")
            .field("device", &self.shared.inner.id)
            .finish()
    }
}

impl Shared {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Forgets the replies that have played out: all but a keyed last one,
    /// which goes on if its producer pushes again. An unkeyed reply ends here,
    /// and the next push starts a new one.
    fn end_played_replies(&self, state: &mut State) {
        let taken = self.inner.ring.taken();
        while let Some(front) = state.replies.front() {
            let last = state.replies.len() == 1;
            if !front.played(taken) || (last && front.key.is_some()) {
                break;
            }
            state.replies.pop_front();
        }
    }

    /// One feeding pass: tops the Ring up to the lead, then tells `wait_idle`.
    /// The pieces it used up stay in the queue's spent list: the app's next
    /// push reuses one and frees the rest, so the feeder (an MMCSS thread)
    /// never frees memory, and a stream of pushes stops allocating.
    fn pump(&self) {
        self.fill(&mut self.lock());
        self.progress.notify_all();
    }

    /// Samples in each of the Device's frames.
    fn channels(&self) -> usize {
        usize::from(self.inner.format.channels)
    }

    fn fill(&self, state: &mut State) {
        let ring = &self.inner.ring;
        let channels = self.channels();
        let room = self.inner.room_below_lead();
        if room == 0 {
            return;
        }
        // Whole frames only: a frame still missing samples waits for its push.
        let take = room.min(state.queue.len() / channels);
        // Dealt out to the replies in the order they were queued. Each starts on
        // a whole frame (`push_piece`).
        let (total, at) = (take * channels, ring.written());
        let mut offset = 0;
        for reply in &mut state.replies {
            if offset == total {
                break;
            }
            let n = reply.queued.min(total - offset);
            let (first, end) = (offset / channels, (offset + n) / channels);
            if end > first {
                reply.place(at + first as u64, (end - first) as u64);
            }
            reply.queued -= n;
            offset += n;
        }
        // Straight from the queue into the Ring, with silence for the rest: an
        // idle agent keeps the stream running without counting Gap, so Gap means
        // only real starvation.
        let queue = &mut state.queue;
        let mut audio = take * channels;
        ring.write_in_place(room, |run| {
            let n = run.len().min(audio);
            queue.take_to(&mut run[..n]);
            run[n..].fill(0.0);
            audio -= n;
        });
    }
}

impl Drop for Playout {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        if let Some(feeder) = self.feeder.take() {
            // The ring wakes it (or, if it isn't waiting yet, is kept until it
            // does), and it stops; a panicked feeder has nothing left to clean up.
            self.shared.inner.doorbell.ring();
            let _ = feeder.join();
        }
        self.shared.inner.release_access();
    }
}

#[cfg(all(test, not(miri), any(target_os = "linux", feature = "fake-backend")))]
// the C core; not under Miri
mod tests;
