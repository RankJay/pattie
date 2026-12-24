//! `Playout` and `Interrupted`: a voice agent's output (ADR 0020).

use super::*;
use std::time::{Duration, Instant};

/// The longest `waitIdle` holds the Playout at a time, and so the longest
/// `close()` waits for it: about one pass of the system.
const IDLE_PIECE: Duration = Duration::from_millis(10);

/// A Playout's SDK object, shared by the JavaScript Playout and the microphone
/// that handed it out, so closing the microphone ends it too.
pub(crate) struct PlayoutSlot {
    /// `None` once closed.
    playout: Mutex<Option<Arc<sdk::Playout>>>,
    /// Held through each piece of a `waitIdle`, which has the Playout too.
    waiting: Mutex<()>,
}

impl PlayoutSlot {
    pub(crate) fn new(playout: sdk::Playout) -> PlayoutSlot {
        PlayoutSlot {
            playout: Mutex::new(Some(Arc::new(playout))),
            waiting: Mutex::new(()),
        }
    }

    fn get(&self) -> Option<Arc<sdk::Playout>> {
        lock(&self.playout).clone()
    }

    /// Ends the Playout. A `waitIdle` in progress lets go of it first, so the
    /// writer (and a closed microphone's Device) is free when this returns.
    pub(crate) fn close(&self) {
        let playout = lock(&self.playout).take();
        drop(lock(&self.waiting));
        drop(playout);
    }

    /// Waits until everything pushed has been heard: false if closed or
    /// cancelled first.
    fn wait_idle(&self, cancelled: &Cancelled) -> bool {
        loop {
            let _waiting = lock(&self.waiting);
            let Some(playout) = self.get() else {
                return false;
            };
            if playout.wait_idle(Instant::now() + IDLE_PIECE) {
                return true;
            }
            if cancelled.get() {
                return false;
            }
        }
    }
}

/// What `interrupt()` cut: the reply listeners were hearing, how much of it they
/// heard, and how much was dropped before it reached them.
#[napi(object)]
pub struct Interrupted {
    /// The reply's name as given to `push(data, { reply })`; null if it was
    /// pushed without one, or nothing was pushed.
    pub reply: Option<String>,
    /// Frames of the reply listeners took, at the microphone's rate.
    pub heard_frames: f64,
    /// Frames dropped from the queue.
    pub discarded_frames: f64,
    /// `heardFrames` in whole milliseconds: what OpenAI Realtime's
    /// `conversation.item.truncate` takes as `audio_end_ms`.
    pub heard_ms: f64,
}

#[napi]
pub struct Playout {
    slot: Arc<PlayoutSlot>,
    /// The microphone's thread: a Microphone has one writer, so it's free.
    waits: Arc<Waits>,
}

impl Playout {
    pub(crate) fn new(slot: Arc<PlayoutSlot>, waits: Arc<Waits>) -> Playout {
        Playout { slot, waits }
    }

    fn get(&self) -> Result<Arc<sdk::Playout>> {
        self.slot
            .get()
            .ok_or_else(|| coded("CLOSED", "this Playout is closed"))
    }
}

#[napi]
impl Playout {
    /// Queues audio (bytes in the playout's format) after what's queued, and
    /// returns at once: how many of the microphone's frames were queued.
    #[napi]
    pub fn push(&self, data: &[u8], reply: Option<String>) -> Result<f64> {
        let playout = self.get()?;
        let frames = match reply {
            Some(reply) => playout.push_reply_bytes(&reply, data),
            None => playout.push_bytes(data),
        };
        Ok(frames as f64)
    }

    /// Stops the current reply: what's still queued is dropped.
    #[napi]
    pub fn interrupt(&self) -> Result<Interrupted> {
        let cut = self.get()?.interrupt();
        Ok(Interrupted {
            heard_ms: frames(cut.heard_ms()),
            heard_frames: frames(cut.heard_frames),
            discarded_frames: frames(cut.discarded_frames),
            reply: cut.reply,
        })
    }

    /// Resolves with true once everything pushed has been heard; false if the
    /// Playout or its microphone was closed first.
    #[napi(ts_return_type = "Promise<boolean>")]
    pub fn wait_idle<'env>(&self, env: &'env Env, cancel: Option<&Cancel>) -> Result<Object<'env>> {
        let slot = self.slot.clone();
        let cancelled = Cancelled::of(cancel);
        self.waits.promise(
            env,
            move || Ok(slot.wait_idle(&cancelled)),
            |_, idle| Ok(idle),
        )
    }

    /// Frames waiting to be played.
    #[napi(getter)]
    pub fn queued_frames(&self) -> Result<f64> {
        Ok(frames(self.get()?.queued_frames()))
    }

    /// Stops playing and gives the microphone's writer back. Closing twice is fine.
    #[napi]
    pub fn close(&self) {
        self.slot.close();
    }
}
