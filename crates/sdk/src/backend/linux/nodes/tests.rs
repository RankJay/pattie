//! Reconnecting, against a scripted stand-in for libpipewire: a real one can't be made
//! to go away at one exact moment.
#![expect(
    clippy::missing_safety_doc,
    reason = "the stand-in's functions are called only by the node, as libpipewire's are"
)]

use super::*;
use crate::Device;
use crate::backend::in_process::InProcessBackend;
use ffi::PwBuffer;
use std::sync::OnceLock;
use std::sync::atomic::AtomicU32;
use std::sync::mpsc::{Receiver, Sender, channel};

/// Far longer than a reconnect takes, for a busy machine.
const LONG: Duration = Duration::from_secs(10);

/// What the stand-in does, and the stream it would call back.
struct Script {
    /// One message per `pw_stream_connect`.
    connects: Mutex<Sender<u32>>,
    connected: AtomicU32,
    /// The connect right after which PipeWire goes away again; 0, none.
    lost_after: u32,
    /// The connect PipeWire refuses; 0, none.
    refused: u32,
    /// The live stream's `data` (the node's `Shared`).
    stream: AtomicPtr<c_void>,
}

impl Script {
    /// PipeWire goes away, as its loop thread reports it.
    fn lose(&self) {
        let data = self.stream.load(Ordering::Acquire);
        let changed = callbacks::EVENTS.state_changed.unwrap();
        // SAFETY: `data` is the node's Shared, which the test keeps alive.
        unsafe { changed(data, STATE_STREAMING, STATE_ERROR, c"gone".as_ptr()) };
    }
}

/// The thread loop, which is also its loop and its one stream.
struct FakeLoop {
    script: Arc<Script>,
    locked: Mutex<bool>,
    unlocked: Condvar,
}

thread_local! {
    /// The script of the next loop made on this thread.
    static NEXT: std::cell::RefCell<Option<Arc<Script>>> = const { std::cell::RefCell::new(None) };
}

/// The `FakeLoop` behind a pointer the stand-in handed out.
fn fake<'a>(ptr: *mut c_void) -> &'a FakeLoop {
    // SAFETY: made by `loop_new`, and used only until `loop_destroy`.
    unsafe { &*ptr.cast::<FakeLoop>() }
}

unsafe extern "C" fn loop_new(_: *const c_char, _: *const c_void) -> *mut c_void {
    let script = NEXT.take().expect("a script for this loop");
    Box::into_raw(Box::new(FakeLoop {
        script,
        locked: Mutex::new(false),
        unlocked: Condvar::new(),
    }))
    .cast()
}

unsafe extern "C" fn loop_destroy(this: *mut c_void) {
    // SAFETY: made by `loop_new`, destroyed once.
    drop(unsafe { Box::from_raw(this.cast::<FakeLoop>()) });
}

unsafe extern "C" fn loop_start(_: *mut c_void) -> c_int {
    0
}

unsafe extern "C" fn loop_stop(_: *mut c_void) {}

unsafe extern "C" fn loop_lock(this: *mut c_void) {
    let this = fake(this);
    let locked = this.locked.lock().unwrap();
    *this.unlocked.wait_while(locked, |locked| *locked).unwrap() = true;
}

/// The loop's thread runs as soon as the lock is free: that is when it reports a loss.
unsafe extern "C" fn loop_unlock(this: *mut c_void) {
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

unsafe extern "C" fn loop_signal(_: *mut c_void, _: bool) {}

unsafe extern "C" fn loop_timed_wait(_: *mut c_void, _: c_int) -> c_int {
    1 // timed out: `stream_connect` has already reported the state
}

unsafe extern "C" fn loop_get_loop(this: *mut c_void) -> *mut c_void {
    this
}

unsafe extern "C" fn properties_new(_: *const c_char) -> *mut c_void {
    std::ptr::dangling_mut::<u64>().cast()
}

unsafe extern "C" fn properties_set(_: *mut c_void, _: *const c_char, _: *const c_char) -> c_int {
    1
}

unsafe extern "C" fn stream_new(
    this: *mut c_void,
    _: *const c_char,
    _: *mut c_void,
    _: *const StreamEvents,
    data: *mut c_void,
) -> *mut c_void {
    fake(this).script.stream.store(data, Ordering::Release);
    this
}

unsafe extern "C" fn stream_connect(
    this: *mut c_void,
    _: c_int,
    _: u32,
    _: c_int,
    _: *mut *const c_void,
    _: u32,
) -> c_int {
    let script = &fake(this).script;
    let count = script.connected.fetch_add(1, Ordering::AcqRel) + 1;
    let _ = script.connects.lock().unwrap().send(count);
    if count == script.refused {
        return -1;
    }
    let data = script.stream.load(Ordering::Acquire);
    let changed = callbacks::EVENTS.state_changed.unwrap();
    // SAFETY: `data` is the node's Shared, as `stream_new` was given it.
    unsafe { changed(data, STATE_UNCONNECTED, STATE_PAUSED, std::ptr::null()) };
    0
}

unsafe extern "C" fn stream_destroy(this: *mut c_void) {
    let stream = &fake(this).script.stream;
    stream.store(std::ptr::null_mut(), Ordering::Release);
}

unsafe extern "C" fn dequeue(_: *mut c_void) -> *mut PwBuffer {
    std::ptr::null_mut()
}

unsafe extern "C" fn queue(_: *mut c_void, _: *mut PwBuffer) -> c_int {
    0
}

unsafe extern "C" fn get_time(_: *mut c_void, _: *mut PwTime, _: usize) -> c_int {
    -1
}

fn stand_in() -> &'static Api {
    static API: OnceLock<Api> = OnceLock::new();
    API.get_or_init(|| Api {
        _library: libloading::os::unix::Library::this().into(),
        thread_loop_new: loop_new,
        thread_loop_start: loop_start,
        thread_loop_lock: loop_lock,
        thread_loop_unlock: loop_unlock,
        thread_loop_stop: loop_stop,
        thread_loop_destroy: loop_destroy,
        thread_loop_signal: loop_signal,
        thread_loop_timed_wait: loop_timed_wait,
        thread_loop_get_loop: loop_get_loop,
        // SAFETY: called with its one named argument and a null, which on Linux's C
        // ABIs reach a function that isn't variadic the same way.
        properties_new: unsafe {
            std::mem::transmute::<
                unsafe extern "C" fn(*const c_char) -> *mut c_void,
                unsafe extern "C" fn(*const c_char, ...) -> *mut c_void,
            >(properties_new)
        },
        properties_set,
        stream_new_simple: stream_new,
        stream_connect,
        stream_destroy,
        stream_dequeue_buffer: dequeue,
        stream_queue_buffer: queue,
        stream_get_time_n: get_time,
    })
}

struct StandInNodes;

impl NodeFactory for StandInNodes {
    fn create(&self, spec: NodeSpec) -> Result<Box<dyn Node>, Error> {
        Ok(Box::new(PipeWireNode::new(stand_in(), spec)?))
    }
}

/// A microphone on the stand-in, its script, and its connects as they're made.
fn microphone(lost_after: u32, refused: u32) -> (Device, Arc<Script>, Receiver<u32>) {
    static NAMESPACE: AtomicU32 = AtomicU32::new(0);
    let (sender, connects) = channel();
    let script = Arc::new(Script {
        connects: Mutex::new(sender),
        connected: AtomicU32::new(0),
        lost_after,
        refused,
        stream: AtomicPtr::new(std::ptr::null_mut()),
    });
    NEXT.set(Some(script.clone()));
    let namespace = format!(
        "pattie-stand-in-{}-{}",
        std::process::id(),
        NAMESPACE.fetch_add(1, Ordering::Relaxed)
    );
    let backend = InProcessBackend::with_nodes(Arc::new(StandInNodes), &namespace, 960).unwrap();
    let mic = Device::builder()
        .name("Agent Mic")
        .backend(Arc::new(backend))
        .create()
        .unwrap();
    assert_eq!(connects.recv_timeout(LONG), Ok(1));
    (mic, script, connects)
}

/// PipeWire going away twice in a row (a restart that crashes once): the second loss
/// came between the reconnect and the watcher noting it, which erased it, and the
/// Device stayed gone.
#[test]
fn a_loss_right_after_a_reconnect_is_reconnected_too() {
    let (_mic, script, connects) = microphone(2, 0);

    script.lose();

    assert_eq!(connects.recv_timeout(LONG), Ok(2));
    assert_eq!(connects.recv_timeout(LONG), Ok(3));
}

#[test]
fn a_refused_reconnect_is_tried_again() {
    let (_mic, script, connects) = microphone(0, 2);

    script.lose();

    assert_eq!(connects.recv_timeout(LONG), Ok(2));
    assert_eq!(connects.recv_timeout(LONG), Ok(3));
}
