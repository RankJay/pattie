//! The stand-in's kept context: its properties, its connection and the stream on it.

use super::*;
use std::sync::atomic::AtomicI32;

/// What the node made: totals, and what's still there.
#[derive(Default)]
pub(in super::super) struct Counts {
    /// Streams with a context of their own.
    pub(in super::super) own_contexts: AtomicU32,
    /// Connections asked for on the kept context.
    pub(in super::super) tries: AtomicU32,
    pub(in super::super) contexts_made: AtomicU32,
    pub(in super::super) contexts: AtomicI32,
    pub(in super::super) connections: AtomicI32,
    pub(in super::super) properties: AtomicI32,
}

// The stream, its properties, a context and a connection are all the loop's pointer, so
// any other pointer handed to these crashes the test.

pub(super) unsafe extern "C" fn stream_new(
    this: *mut c_void,
    _: *const c_char,
    _: *mut c_void,
) -> *mut c_void {
    this
}

pub(super) unsafe extern "C" fn stream_add_listener(
    this: *mut c_void,
    listener: *mut ffi::Listener,
    events: *const StreamEvents,
    data: *mut c_void,
) {
    // SAFETY: `data` is the node's Shared.
    let shared = unsafe { &*data.cast::<Shared>() };
    assert_eq!(listener, shared.listener.get());
    assert!(std::ptr::eq(events, &raw const callbacks::EVENTS));
    fake(this).script.stream.store(data, Ordering::Release);
}

pub(super) unsafe extern "C" fn stream_get_properties(this: *mut c_void) -> *const c_void {
    this
}

pub(super) unsafe extern "C" fn properties_copy(this: *const c_void) -> *mut c_void {
    let counts = &fake(this.cast_mut()).script.counts;
    counts.properties.fetch_add(1, Ordering::AcqRel);
    this.cast_mut()
}

pub(super) unsafe extern "C" fn properties_free(this: *mut c_void) {
    let counts = &fake(this).script.counts;
    counts.properties.fetch_sub(1, Ordering::AcqRel);
}

pub(super) unsafe extern "C" fn context_new(
    this: *mut c_void,
    properties: *mut c_void,
    _: usize,
) -> *mut c_void {
    assert_eq!(
        properties, this,
        "the Device's own, for rules that match them"
    );
    let counts = &fake(this).script.counts;
    counts.contexts_made.fetch_add(1, Ordering::AcqRel);
    counts.contexts.fetch_add(1, Ordering::AcqRel);
    this
}

pub(super) unsafe extern "C" fn context_destroy(this: *mut c_void) {
    let counts = &fake(this).script.counts;
    counts.contexts.fetch_sub(1, Ordering::AcqRel);
    // SAFETY: the copy `context_new` took.
    unsafe { properties_free(this) };
}

/// Takes the properties, connected or not.
pub(super) unsafe extern "C" fn context_connect(
    this: *mut c_void,
    properties: *mut c_void,
    _: usize,
) -> *mut c_void {
    // SAFETY: a copy the node hands over.
    unsafe { properties_free(properties) };
    let script = &fake(this).script;
    script.counts.tries.fetch_add(1, Ordering::AcqRel);
    if script.away.load(Ordering::Acquire) {
        return std::ptr::null_mut();
    }
    script.counts.connections.fetch_add(1, Ordering::AcqRel);
    this
}

pub(super) unsafe extern "C" fn core_disconnect(this: *mut c_void) -> c_int {
    let script = &fake(this).script;
    let stream = script.stream.load(Ordering::Acquire);
    assert!(
        stream.is_null(),
        "PipeWire would destroy the stream, and then the node too"
    );
    let counts = &script.counts;
    counts.connections.fetch_sub(1, Ordering::AcqRel);
    0
}
