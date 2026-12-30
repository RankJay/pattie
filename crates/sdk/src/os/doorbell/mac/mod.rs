//! The doorbell on macOS: a number in shared memory, and Apple's "wait on address"
//! calls, which let one process sleep until another changes it (ADR 0032).

mod calls;
mod memory;
#[cfg(all(test, not(miri)))] // real memory and processes, which Miri can't run
mod tests;

use crate::Error;
use calls::Calls;
use memory::SharedNumber;
use std::ptr;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

const QUIET: u32 = 0;
const RUNG: u32 = 1;

/// One number, `RUNG` from a ring until a waiter takes it, so rings nobody waited
/// for are one wake-up. It has memory of its own, which the In-process core rings by
/// address; the macOS Backend will put it in the memory the Plug-in lends (ADR 0032).
#[derive(Debug)]
pub(super) struct Bell {
    number: SharedNumber,
    calls: &'static Calls,
}

/// Rings the bell whose number is at address `raw`.
///
/// # Safety
///
/// `raw` is a live `Bell`'s number, or another view of the same memory.
pub(super) unsafe fn ring_raw(raw: u64) {
    // `Bell::new` found the calls, or there would be no bell to ring.
    let (Ok(address), Some(calls)) = (usize::try_from(raw), calls::find()) else {
        return;
    };
    // SAFETY: live, aligned and only used atomically (the caller's contract).
    let number = unsafe { &*ptr::with_exposed_provenance::<AtomicU32>(address) };
    // Already rung and not yet taken: whoever rang it woke the waiter.
    if number.swap(RUNG, Ordering::AcqRel) == QUIET {
        calls.wake_one(number);
    }
}

impl Bell {
    pub(super) fn raw(&self) -> u64 {
        self.number.address()
    }

    /// `NoBackend` on a macOS without the calls (before 14.4).
    pub(super) fn new() -> Result<Bell, Error> {
        let calls = calls::find().ok_or(Error::NoBackend)?;
        let number = SharedNumber::new()?;
        Ok(Bell { number, calls })
    }

    pub(super) fn ring(&self) {
        // SAFETY: our own number.
        unsafe { ring_raw(self.raw()) };
    }

    pub(super) fn wait(&self, timeout: Option<Duration>) -> bool {
        let number = self.number.get();
        let rung = || number.swap(QUIET, Ordering::AcqRel) == RUNG;
        // Too far ahead for an Instant is as long as it takes.
        let deadline = timeout.and_then(|timeout| Instant::now().checked_add(timeout));
        loop {
            if rung() {
                return true;
            }
            let left = deadline.map(|at| at.saturating_duration_since(Instant::now()));
            // Woken with nothing to take: that ring was taken already, so wait on.
            if left == Some(Duration::ZERO) || !self.calls.sleep_while(number, QUIET, left) {
                return rung(); // timed out (or interrupted, which a caller treats alike)
            }
        }
    }
}
