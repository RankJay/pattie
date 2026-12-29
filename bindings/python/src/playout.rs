//! `Playout` and `Interrupted`.

use super::*;

/// The longest wait_idle() holds the Playout at a time, and so the longest
/// close() waits for it: about one pass of the system.
const IDLE_PIECE: Duration = Duration::from_millis(10);

/// What interrupt() cut: the reply listeners were hearing and how much of it they
/// heard, and how much was dropped before it reached them.
#[pyclass(module = "pattie", frozen, eq)]
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Interrupted {
    /// The reply's name as given to push(reply=...); None if it was pushed
    /// without one, or nothing was pushed.
    #[pyo3(get)]
    reply: Option<String>,
    /// Frames of the reply that listeners took, at the microphone's rate.
    #[pyo3(get)]
    heard_frames: u64,
    /// Frames dropped from the queue.
    #[pyo3(get)]
    discarded_frames: u64,
    /// `heard_frames` in whole milliseconds, from the SDK (which knows the rate).
    heard_ms: u64,
}

#[pymethods]
impl Interrupted {
    /// `heard_frames` in whole milliseconds: what OpenAI Realtime's
    /// `conversation.item.truncate` takes as `audio_end_ms`.
    #[getter]
    fn heard_ms(&self) -> u64 {
        self.heard_ms
    }

    fn __repr__(&self) -> String {
        format!(
            "Interrupted(reply={}, heard_frames={}, discarded_frames={})",
            self.reply
                .as_deref()
                .map_or_else(|| "None".to_owned(), |reply| format!("{reply:?}")),
            self.heard_frames,
            self.discarded_frames
        )
    }
}

/// A voice agent's output (Microphone.playout()): audio pushed at any speed is
/// played at the listeners' pace; interrupt() stops it at once.
#[pyclass(module = "pattie")]
pub(crate) struct Playout {
    pub(crate) slot: Arc<Slot<sdk::Playout>>,
}

impl Playout {
    /// Waits, without the GIL, until everything pushed has been heard or `end`
    /// passes, and says whether it was. `None` once closed.
    fn idle_by(&self, end: Instant) -> Option<bool> {
        loop {
            let piece = end.min(Instant::now() + IDLE_PIECE);
            let idle = self.slot.long(|playout| playout.wait_idle(piece))?;
            if idle || Instant::now() >= end {
                return Some(idle);
            }
        }
    }
}

fn playout_closed() -> PyErr {
    PyValueError::new_err("this Playout is closed")
}

#[pymethods]
impl Playout {
    /// Queues audio (in the playout's format) after what's already queued, and
    /// returns at once. Returns how many of the microphone's frames were queued.
    /// `reply` names the reply it belongs to (OpenAI's item id): the same name
    /// goes on with that reply even after the audio stalled, and another starts
    /// a new one. Without it, a reply ends once all of it has played.
    ///
    /// Each reply starts on a whole frame: part of one left at the end of the last
    /// reply is dropped. So push audio that runs on without a break under one name,
    /// or none: a new name partway through a frame turns the rest to noise.
    #[pyo3(signature = (data, reply = None))]
    fn push(
        &self,
        py: Python<'_>,
        data: &Bound<'_, PyAny>,
        reply: Option<String>,
    ) -> PyResult<usize> {
        let bytes = audio_bytes(data)?;
        // Copied once with the GIL held; converting and queueing (and freeing the
        // copy) without it, so other threads go on meanwhile.
        py.detach(move || {
            self.slot.long(|playout| match reply {
                Some(reply) => playout.push_reply_bytes(&reply, &bytes),
                None => playout.push_bytes(&bytes),
            })
        })
        .ok_or_else(playout_closed)
    }

    /// Stops the current reply: whatever is still queued is dropped, and the
    /// result says which reply listeners were hearing and how much of it.
    fn interrupt(&self, py: Python<'_>) -> PyResult<Interrupted> {
        // It waits for a push in another thread to finish copying
        // its audio, or converting it if it's short.
        let cut = py
            .detach(|| self.slot.long(sdk::Playout::interrupt))
            .ok_or_else(playout_closed)?;
        let heard_ms = cut.heard_ms();
        Ok(Interrupted {
            reply: cut.reply,
            heard_frames: cut.heard_frames,
            discarded_frames: cut.discarded_frames,
            heard_ms,
        })
    }

    /// Waits until everything pushed has been heard: True then, False if
    /// `timeout` (seconds) ran out first, or the Playout or its microphone was
    /// closed (from another thread, say: the wait then ends within about 10 ms).
    #[pyo3(signature = (timeout = None))]
    fn wait_idle(&self, py: Python<'_>, timeout: Option<f64>) -> PyResult<bool> {
        let deadline = deadline(timeout)?;
        self.slot.short(|_| ()).ok_or_else(playout_closed)?;
        // In 100 ms pieces, as Microphone.wait_for_playout: Ctrl+C gets through
        // between them.
        loop {
            match py.detach(|| self.idle_by(piece_end(deadline))) {
                Some(true) => return Ok(true),
                None => return Ok(false), // closed meanwhile
                Some(false) if Instant::now() >= deadline => return Ok(false),
                Some(false) => py.check_signals()?,
            }
        }
    }

    /// Frames waiting to be played.
    #[getter]
    fn queued_frames(&self) -> PyResult<u64> {
        self.slot
            .short(sdk::Playout::queued_frames)
            .ok_or_else(playout_closed)
    }

    /// Stops playing and gives the microphone's writer back. Closing twice is fine.
    fn close(&self, py: Python<'_>) {
        // Ending it waits for its feeder thread, so without the GIL.
        py.detach(|| self.slot.close());
    }

    fn __enter__(slf: Py<Self>) -> Py<Self> {
        slf
    }

    fn __exit__(
        &self,
        py: Python<'_>,
        _kind: Option<&Bound<'_, PyAny>>,
        _value: Option<&Bound<'_, PyAny>>,
        _traceback: Option<&Bound<'_, PyAny>>,
    ) -> bool {
        self.close(py);
        false
    }
}
