//! A scripted stand-in for libpipewire: a real one can't be made to go away at one
//! exact moment.
mod context;
mod thread_loop;

use super::*;
use crate::backend::in_process::InProcessBackend;
use ffi::PwBuffer;
use std::sync::OnceLock;
use std::sync::mpsc::{Sender, channel};
use thread_loop::*;

/// What the stand-in does, and the stream it would call back.
pub(super) struct Script {
    /// PipeWire refuses every connection, and what the node does meanwhile.
    pub(super) away: AtomicBool,
    pub(super) counts: context::Counts,
    /// One message per `pw_stream_connect`.
    pub(super) connects: Mutex<Sender<u32>>,
    pub(super) connected: AtomicU32,
    /// The connect right after which PipeWire goes away again; 0, none.
    pub(super) lost_after: u32,
    /// The connect PipeWire refuses; 0, none.
    pub(super) refused: u32,
    /// PipeWire takes connections and doesn't answer them.
    pub(super) silent: AtomicBool,
    /// A wait for PipeWire's answer starts only once the Device is closing.
    pub(super) wait_after_close: AtomicBool,
    /// How many waits for PipeWire's answer have started.
    pub(super) waits: AtomicU32,
    /// The live stream's `data` (the node's `Shared`).
    pub(super) stream: AtomicPtr<c_void>,
}

impl Script {
    /// PipeWire goes away, as its loop thread reports it.
    pub(super) fn lose(&self) {
        let data = self.stream.load(Ordering::Acquire);
        let changed = callbacks::EVENTS.state_changed.unwrap();
        // SAFETY: `data` is the node's Shared, which the test keeps alive.
        unsafe { changed(data, STATE_STREAMING, STATE_ERROR, c"gone".as_ptr()) };
    }

    /// Waits until the node is closing, and long enough for its wake-up to be sent.
    #[expect(clippy::disallowed_methods, reason = "a coarse wait in a test")]
    fn until_closing(&self) {
        // SAFETY: `data` is the node's Shared. This runs on the watcher's thread, which
        // holds an `Arc` of it until it returns.
        let shared = unsafe { &*self.stream.load(Ordering::Acquire).cast::<Shared>() };
        while !shared.watch_state().closing {
            std::thread::yield_now();
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

unsafe extern "C" fn properties_new(_: *const c_char) -> *mut c_void {
    std::ptr::dangling_mut::<u64>().cast()
}

unsafe extern "C" fn properties_set(_: *mut c_void, _: *const c_char, _: *const c_char) -> c_int {
    1
}

unsafe extern "C" fn stream_new_simple(
    this: *mut c_void,
    _: *const c_char,
    _: *mut c_void,
    _: *const StreamEvents,
    data: *mut c_void,
) -> *mut c_void {
    let script = &fake(this).script;
    script.counts.own_contexts.fetch_add(1, Ordering::AcqRel);
    script.stream.store(data, Ordering::Release);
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
    if script.away.load(Ordering::Acquire) {
        return -1;
    }
    if count == script.refused {
        return -1;
    }
    if script.silent.load(Ordering::Acquire) {
        return 0;
    }
    let data = script.stream.load(Ordering::Acquire);
    let changed = callbacks::EVENTS.state_changed.unwrap();
    // SAFETY: `data` is the node's Shared, as `stream_new_simple` was given it.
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
        properties_copy: context::properties_copy,
        properties_free: context::properties_free,
        context_new: context::context_new,
        context_connect: context::context_connect,
        context_destroy: context::context_destroy,
        core_disconnect: context::core_disconnect,
        stream_new_simple,
        stream_new: context::stream_new,
        stream_add_listener: context::stream_add_listener,
        stream_get_properties: context::stream_get_properties,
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
pub(super) fn microphone(lost_after: u32, refused: u32) -> (Device, Arc<Script>, Receiver<u32>) {
    static NAMESPACE: AtomicU32 = AtomicU32::new(0);
    let (sender, connects) = channel();
    let script = Arc::new(Script {
        away: AtomicBool::new(false),
        counts: context::Counts::default(),
        connects: Mutex::new(sender),
        connected: AtomicU32::new(0),
        lost_after,
        refused,
        silent: AtomicBool::new(false),
        wait_after_close: AtomicBool::new(false),
        waits: AtomicU32::new(0),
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
