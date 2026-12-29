//! The Fake backend with connections that lend the Ring's memory, as the macOS Plug-in will.

use pattie::Error;
use pattie::backend::{Backend, Connection, LentMemory};
use std::alloc::{Layout, alloc_zeroed, dealloc};
use std::ptr::NonNull;
use std::sync::{Arc, Mutex};

/// What happened to the lent memory and the connection that lent it, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// Memory at this address.
    Lent(usize),
    ConnectionClosed,
    /// The memory at this address was given back.
    Freed(usize),
}

pub type Events = Arc<Mutex<Vec<Event>>>;

/// A Backend whose connections lend memory of whole 16 KiB pages, as Apple Silicon does.
pub struct LendingBackend {
    backend: Arc<dyn Backend>,
    can_lend: Result<usize, Error>,
    pub events: Events,
}

impl LendingBackend {
    /// `backend`, able to lend at most so many bytes for a Ring, or failing with this error.
    pub fn new(backend: Arc<dyn Backend>, can_lend: Result<usize, Error>) -> Arc<LendingBackend> {
        Arc::new(LendingBackend {
            backend,
            can_lend,
            events: Events::default(),
        })
    }
}

impl Backend for LendingBackend {
    fn connect(&self) -> Result<Box<dyn Connection>, Error> {
        Ok(Box::new(LendingConnection {
            connection: Some(self.backend.connect()?),
            can_lend: self.can_lend,
            events: self.events.clone(),
        }))
    }

    fn lead_frames(&self) -> u32 {
        self.backend.lead_frames()
    }
}

struct LendingConnection {
    connection: Option<Box<dyn Connection>>,
    can_lend: Result<usize, Error>,
    events: Events,
}

impl Connection for LendingConnection {
    fn send(&mut self, code: u32, input: &[u8], output: &mut [u8]) -> Result<usize, Error> {
        self.connection.as_mut().unwrap().send(code, input, output)
    }

    fn lend_ring_memory(&mut self, bytes: usize) -> Result<Option<Box<dyn LentMemory>>, Error> {
        let lent = bytes.next_multiple_of(16_384).min(self.can_lend?);
        let layout = Layout::from_size_align(lent, 16_384).unwrap();
        // SAFETY: the layout's size is not zero: a Ring has a header.
        let start = NonNull::new(unsafe { alloc_zeroed(layout) }).unwrap();
        let events = self.events.clone();
        let lent = Event::Lent(start.as_ptr() as usize);
        events.lock().unwrap().push(lent);
        Ok(Some(Box::new(Pages {
            start,
            layout,
            events,
        })))
    }
}

impl Drop for LendingConnection {
    fn drop(&mut self) {
        drop(self.connection.take());
        self.events.lock().unwrap().push(Event::ConnectionClosed);
    }
}

struct Pages {
    start: NonNull<u8>,
    layout: Layout,
    events: Events,
}

// SAFETY: plain bytes this value owns; the Ring's two sides share them by its protocol.
unsafe impl Send for Pages {}
// SAFETY: as above.
unsafe impl Sync for Pages {}

// SAFETY: one zeroed, page-aligned allocation of `layout.size()` bytes, freed only on drop.
unsafe impl LentMemory for Pages {
    fn memory(&self) -> NonNull<[u8]> {
        NonNull::slice_from_raw_parts(self.start, self.layout.size())
    }
}

impl Drop for Pages {
    fn drop(&mut self) {
        let freed = Event::Freed(self.start.as_ptr() as usize);
        self.events.lock().unwrap().push(freed);
        // SAFETY: allocated in `lend_ring_memory` with this layout.
        unsafe { dealloc(self.start.as_ptr(), self.layout) };
    }
}
