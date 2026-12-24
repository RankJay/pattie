//! `Slot`: a Playout or LiveWriter that its Python object and the microphone
//! that handed it out share, so closing either one ends it.

use super::*;

/// `close()` is always the last to let go, never a call in progress in another
/// thread: whoever lets go last frees the writer (and a closed microphone's
/// Device, which the system can take seconds over), so a call would do it after
/// `close()` had returned, and with the GIL held.
pub(crate) struct Slot<T> {
    /// `None` once closed. Locked only for moments, so with the GIL held too.
    value: RwLock<Option<Arc<T>>>,
    /// Read-locked through each `long` call, and only without the GIL.
    calls: RwLock<()>,
}

impl<T> Slot<T> {
    pub(crate) fn new(value: T) -> Arc<Slot<T>> {
        Arc::new(Slot {
            value: RwLock::new(Some(Arc::new(value))),
            calls: RwLock::new(()),
        })
    }

    /// Runs a call that's over in a moment, so the GIL can stay held. `None`
    /// once closed.
    pub(crate) fn short<R>(&self, call: impl FnOnce(&T) -> R) -> Option<R> {
        let value = self.value.read().unwrap_or_else(PoisonError::into_inner);
        value.as_deref().map(call)
    }

    /// Runs a call that can take a while, without the GIL: `close()` waits for
    /// it, but `short` calls don't. `None` once closed.
    pub(crate) fn long<R>(&self, call: impl FnOnce(&T) -> R) -> Option<R> {
        let _call = self.calls.read().unwrap_or_else(PoisonError::into_inner);
        // Declared after `_call`, so let go of before it. A clone: a `close()`
        // waiting for `value` would stop the `short` calls until this one ends.
        let value = self
            .value
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()?;
        Some(call(&value))
    }

    /// Ends it, once the calls in progress have let go. Without the GIL.
    pub(crate) fn close(&self) {
        let value = self
            .value
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        // Held until it's gone, so a second close() returns no sooner.
        let _calls = self.calls.write().unwrap_or_else(PoisonError::into_inner);
        drop(value);
    }
}
