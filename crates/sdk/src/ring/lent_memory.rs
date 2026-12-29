//! Ring memory that a Connection hands out instead of the SDK allocating it.

use super::{RingMemory, Source};
use std::ptr::NonNull;

/// Memory for one Ring, lent by the system side (`Connection::lend_ring_memory`).
/// Dropping it gives the memory back: the SDK does so once, after the connection
/// it came from has closed.
///
/// # Safety
///
/// Until it is dropped, `memory` stays the same, is aligned to 64 bytes and may be
/// read and written. It is all zero when lent. Only the two sides of the Ring touch
/// it, the system side not before Create Device.
pub unsafe trait LentMemory: Send + Sync {
    /// The memory: at least the bytes asked for (a system may round them up to whole
    /// pages).
    fn memory(&self) -> NonNull<[u8]>;
}

impl RingMemory {
    /// As `with_format`, in memory the system side lent: `Err` hands back memory too
    /// small for the Ring.
    pub(crate) fn in_lent(
        lent: Box<dyn LentMemory>,
        capacity_frames: u32,
        sample_rate: u32,
        channels: u16,
    ) -> Result<Self, Box<dyn LentMemory>> {
        let bytes = Self::bytes_for(capacity_frames, channels);
        let memory = lent.memory();
        if memory.len() < bytes {
            return Err(lent);
        }
        let ring = RingMemory {
            ptr: memory.cast(),
            bytes,
            source: Source::Lent(lent),
        };
        Ok(ring.with_header(capacity_frames, sample_rate, channels))
    }
}
