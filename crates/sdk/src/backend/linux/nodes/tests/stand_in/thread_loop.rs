//! The stand-in's thread loop: a lock, and waits that a signal ends.

use super::*;
use std::cell::RefCell;

/// The thread loop, which is also its loop and its one stream.
pub(super) struct FakeLoop {
    pub(super) script: Arc<Script>,
    locked: Mutex<bool>,
    unlocked: Condvar,
    signals: AtomicU32,
    signalled: Condvar,
}

thread_local! {
    /// The script of the next loop made on this thread.
    pub(super) static NEXT: RefCell<Option<Arc<Script>>> = const { RefCell::new(None) };
}

/// The `FakeLoop` behind a pointer the stand-in handed out.
pub(super) fn fake<'a>(ptr: *mut c_void) -> &'a FakeLoop {
    // SAFETY: made by `loop_new`, and used only until `loop_destroy`.
    unsafe { &*ptr.cast::<FakeLoop>() }
}

pub(super) unsafe extern "C" fn loop_new(_: *const c_char, _: *const c_void) -> *mut c_void {
    let script = NEXT.take().expect("a script for this loop");
    Box::into_raw(Box::new(FakeLoop {
        script,
        locked: Mutex::new(false),
        unlocked: Condvar::new(),
        signals: AtomicU32::new(0),
        signalled: Condvar::new(),
    }))
    .cast()
}

pub(super) unsafe extern "C" fn loop_destroy(this: *mut c_void) {
    // SAFETY: made by `loop_new`, destroyed once.
    drop(unsafe { Box::from_raw(this.cast::<FakeLoop>()) });
}

pub(super) unsafe extern "C" fn loop_start(_: *mut c_void) -> c_int {
    0
}

pub(super) unsafe extern "C" fn loop_stop(_: *mut c_void) {}

pub(super) unsafe extern "C" fn loop_lock(this: *mut c_void) {
    let this = fake(this);
    let locked = this.locked.lock().unwrap();
    *this.unlocked.wait_while(locked, |locked| *locked).unwrap() = true;
}

/// The loop's thread runs as soon as the lock is free: that is when it reports a loss.
pub(super) unsafe extern "C" fn loop_unlock(this: *mut c_void) {
    let this = fake(this);
    *this.locked.lock().unwrap() = false;
    this.unlocked.notify_one();
    let script = &this.script;
    if script.connected.load(Ordering::Acquire) == script.lost_after
        && !script.stream.load(Ordering::Acquire).is_null()
    {
        script.lose();
    }
}

/// As the real one: it wakes only a wait that has started.
pub(super) unsafe extern "C" fn loop_signal(this: *mut c_void, _: bool) {
    let this = fake(this);
    this.signals.fetch_add(1, Ordering::AcqRel);
    this.signalled.notify_all();
}

/// Unlocks the loop, waits for a signal, and locks it again; 1, timed out.
pub(super) unsafe extern "C" fn loop_timed_wait(this: *mut c_void, seconds: c_int) -> c_int {
    let this = fake(this);
    if this.script.wait_after_close.load(Ordering::Acquire) {
        this.script.until_closing();
    }
    let mut locked = this.locked.lock().unwrap();
    let before = this.signals.load(Ordering::Acquire);
    this.script.waits.fetch_add(1, Ordering::AcqRel);
    *locked = false;
    this.unlocked.notify_one();
    let limit = Duration::from_secs(seconds.try_into().unwrap());
    let (locked, waited) = this
        .signalled
        .wait_timeout_while(locked, limit, |_| {
            this.signals.load(Ordering::Acquire) == before
        })
        .unwrap();
    *this.unlocked.wait_while(locked, |locked| *locked).unwrap() = true;
    c_int::from(waited.timed_out())
}

pub(super) unsafe extern "C" fn loop_get_loop(this: *mut c_void) -> *mut c_void {
    this
}
