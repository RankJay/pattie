//! The PipeWire context a Device keeps once PipeWire has refused a reconnect.
//!
//! A new Device's stream makes its own context (`pw_stream_new_simple`): it reads
//! PipeWire's configuration, loads its modules and joins D-Bus. Doing that for every
//! retry, ten times a second for each Device, costs 1 ms of CPU time each. With a kept
//! context a retry only opens PipeWire's socket.

use super::callbacks::EVENTS;
use super::*;

impl Shared {
    fn context(&self) -> std::sync::MutexGuard<'_, Option<Context>> {
        self.context.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Destroys the current stream if there is one. If PipeWire refused it, the next one
    /// gets a context to keep. Needs the thread loop's lock.
    pub(super) fn destroy_stream(&self) {
        let old = self.stream.swap(std::ptr::null_mut(), Ordering::AcqRel);
        if old.is_null() {
            return;
        }
        let refused = self.refused.swap(false, Ordering::AcqRel);
        let mut context = self.context();
        if refused && context.is_none() {
            // SAFETY: the old stream is live, on this loop, locked by this thread; the
            // node destroys the context before the loop.
            *context = unsafe { Context::like(self.api, self.thread_loop, old) };
        }
        // SAFETY: the old stream is live, destroyed once, under the lock; it makes no
        // more callbacks after this returns.
        unsafe { (self.api.stream_destroy)(old) };
    }

    /// Connects the kept context to PipeWire; false if PipeWire isn't there. True without
    /// one: a stream with its own context connects itself. Needs the thread loop's lock,
    /// and no stream.
    pub(super) fn reach_pipewire(&self) -> bool {
        self.context().as_mut().is_none_or(Context::connect)
    }

    /// A new stream, not connected yet, on the kept context if there is one; null on
    /// failure.
    ///
    /// # Safety
    ///
    /// This thread holds the thread loop's lock, and `reach_pipewire` returned true under
    /// it. The last stream is destroyed. `props` are live properties, which the stream
    /// takes. This Shared is alive, and not moved, until the stream is destroyed.
    pub(super) unsafe fn new_stream(&self, props: *mut c_void) -> *mut c_void {
        let api = self.api;
        let data = std::ptr::from_ref(self).cast_mut().cast::<c_void>();
        let context = self.context();
        let Some(context) = context.as_ref() else {
            // SAFETY: the thread loop is live; its loop lives as long as it does.
            let pw_loop = unsafe { (api.thread_loop_get_loop)(self.thread_loop) };
            // SAFETY: the loop is live and locked; the stream takes ownership of
            // `props`; EVENTS is static, and `data` outlives the stream.
            return unsafe {
                (api.stream_new_simple)(pw_loop, self.name.as_ptr(), props, &EVENTS, data)
            };
        };
        // SAFETY: `reach_pipewire` connected the context; the stream takes ownership of
        // `props`.
        let stream = unsafe { (api.stream_new)(context.pw_core, self.name.as_ptr(), props) };
        if !stream.is_null() {
            // SAFETY: the stream is live; EVENTS is static; the listener and `data` outlive
            // the stream, and the last stream, which used the listener too, is destroyed.
            unsafe { (api.stream_add_listener)(stream, self.listener.get(), &EVENTS, data) };
        }
        stream
    }

    /// Lets go of the kept context. Needs the thread loop's lock, and no stream.
    pub(super) fn destroy_context(&self) {
        *self.context() = None;
    }
}

/// A PipeWire context, and its connection while there is one. Every method, and dropping
/// it, needs the thread loop's lock; its stream is destroyed first.
pub(super) struct Context {
    api: &'static Api,
    context: *mut c_void,
    /// What the refused stream asked PipeWire for, with PipeWire's own settings and
    /// environment variables applied: which PipeWire to connect to is one of them.
    properties: *mut c_void,
    /// The connection (`struct pw_core`); null while there is none.
    pw_core: *mut c_void,
}

impl Context {
    /// A context, not connected yet, for streams like `stream`; `None` if out of memory.
    ///
    /// # Safety
    ///
    /// `stream` is live and runs on `thread_loop`, which is locked by this thread and
    /// outlives the context.
    unsafe fn like(
        api: &'static Api,
        thread_loop: *mut c_void,
        stream: *mut c_void,
    ) -> Option<Context> {
        // SAFETY: the stream is live; the properties stay its own.
        let properties = unsafe { (api.stream_get_properties)(stream) };
        // SAFETY: as live as the stream; the copy is this context's.
        let properties = unsafe { (api.properties_copy)(properties) };
        if properties.is_null() {
            return None;
        }
        // SAFETY: the thread loop is live; its loop lives as long as it does.
        let pw_loop = unsafe { (api.thread_loop_get_loop)(thread_loop) };
        // PipeWire's configuration can have rules for the Device by its properties, so
        // the context gets them too, as a stream's own context does.
        // SAFETY: as above; null (no properties) if out of memory.
        let known_by = unsafe { (api.properties_copy)(properties) };
        // SAFETY: the loop is live and locked; the context takes ownership of `known_by`;
        // no user data.
        let context = unsafe { (api.context_new)(pw_loop, known_by, 0) };
        if context.is_null() {
            // SAFETY: copied above, freed once.
            unsafe { (api.properties_free)(properties) };
            return None;
        }
        Some(Context {
            api,
            context,
            properties,
            pw_core: std::ptr::null_mut(),
        })
    }

    /// Connects as a stream with its own context does: libpipewire picks the socket.
    fn connect(&mut self) -> bool {
        self.disconnect();
        // SAFETY: the properties are live; null on failure, which the next call accepts.
        let properties = unsafe { (self.api.properties_copy)(self.properties) };
        // SAFETY: the context is live and its loop locked; it takes ownership of the
        // copy, whether or not it connects. Null if it can't connect.
        self.pw_core = unsafe { (self.api.context_connect)(self.context, properties, 0) };
        !self.pw_core.is_null()
    }

    fn disconnect(&mut self) {
        let pw_core = std::mem::replace(&mut self.pw_core, std::ptr::null_mut());
        if !pw_core.is_null() {
            // SAFETY: made by `connect`, disconnected once, with no stream left on it.
            unsafe { (self.api.core_disconnect)(pw_core) };
        }
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        self.disconnect();
        // SAFETY: made in `like`, destroyed once; the loop is live and locked.
        unsafe { (self.api.context_destroy)(self.context) };
        // SAFETY: copied in `like`, freed once.
        unsafe { (self.api.properties_free)(self.properties) };
    }
}
