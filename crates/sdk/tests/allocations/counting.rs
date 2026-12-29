//! The allocator that counts who allocates, for this suite.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering};

struct Counting;

/// Allocations while `app` runs, and by any thread but this one (a feeder). A feeder's
/// frees count too: freeing minutes of audio takes the heap's lock as well.
static APP: AtomicU64 = AtomicU64::new(0);
static FEEDER: AtomicU64 = AtomicU64::new(0);

/// Who allocates on this thread.
#[derive(Clone, Copy, PartialEq)]
enum Who {
    Feeder,
    App,
    /// The Fake backend's side, which returns a new buffer per pass.
    System,
}

thread_local! {
    static WHO: Cell<Who> = const { Cell::new(Who::Feeder) };
}

fn count() {
    match WHO.try_with(Cell::get) {
        Ok(Who::App) => APP.fetch_add(1, Ordering::Relaxed),
        Ok(Who::Feeder) => FEEDER.fetch_add(1, Ordering::Relaxed),
        _ => 0,
    };
}

// SAFETY: every call goes to the system's allocator unchanged; counting touches
// only atomics and a thread-local with no destructor, which never allocate.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count();
        // SAFETY: the caller's contract, passed on.
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if WHO.try_with(Cell::get) == Ok(Who::Feeder) {
            FEEDER.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: as above.
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        count();
        // SAFETY: as above.
        unsafe { System.realloc(ptr, layout, size) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

/// Runs `call` counted as the app's.
pub(crate) fn app<T>(call: impl FnOnce() -> T) -> T {
    WHO.set(Who::App);
    let result = call();
    WHO.set(Who::System);
    result
}

/// What `pass` allocates over 200 passes after 50 to settle, as (app, feeder).
pub(crate) fn steady(mut pass: impl FnMut()) -> (u64, u64) {
    WHO.set(Who::System);
    (0..50).for_each(|_| pass());
    let before = (APP.load(Ordering::Relaxed), FEEDER.load(Ordering::Relaxed));
    (0..200).for_each(|_| pass());
    (
        APP.load(Ordering::Relaxed) - before.0,
        FEEDER.load(Ordering::Relaxed) - before.1,
    )
}
