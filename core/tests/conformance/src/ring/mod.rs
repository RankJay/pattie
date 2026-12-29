//! A standalone Ring: app memory with the Core attached, for the Ring tests.

use crate::RingMemory;
use crate::ffi::*;
use std::mem::MaybeUninit;

mod system_side;

/// The system side's private view of a Ring's counters (`pattie_ring`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RingCounters {
    pub capacity: u32,
    pub read: u64,
    pub gap: u64,
    pub write: u64,
    pub overflow: u64,
}

/// A standalone Ring for the Ring tests: app memory with the core attached.
/// `app_*` methods do what the SDK does; `system_*` methods call the core.
pub struct Ring {
    memory: RingMemory,
    view: Box<pattie_ring>,
}

impl Ring {
    pub fn bytes_for(capacity_frames: u32) -> usize {
        RingMemory::bytes_for(capacity_frames)
    }

    pub fn bytes_for_format(capacity_frames: u32, channels: u16) -> usize {
        RingMemory::bytes_for_format(capacity_frames, channels)
    }

    /// A correctly laid-out Ring the system side accepted.
    pub fn new(capacity_frames: u32) -> Self {
        Self::attach(capacity_frames, Self::bytes_for(capacity_frames)).expect("attach failed")
    }

    /// Tells the system side the Ring is `memory_len` bytes and claims
    /// `capacity_frames` in its header, whether or not those agree.
    pub fn attach(capacity_frames: u32, memory_len: usize) -> Result<Self, pattie_status> {
        Self::attach_memory(RingMemory::with_claim(capacity_frames, memory_len))
    }

    /// A correctly laid-out Ring of that format the system side accepted.
    pub fn with_format(capacity_frames: u32, sample_rate: u32, channels: u16) -> Self {
        Self::attach_format(
            capacity_frames,
            sample_rate,
            channels,
            RingMemory::bytes_for_format(capacity_frames, channels),
        )
        .expect("attach failed")
    }

    /// As `attach`, with the header also claiming a sample rate and channels.
    pub fn attach_format(
        capacity_frames: u32,
        sample_rate: u32,
        channels: u16,
        memory_len: usize,
    ) -> Result<Self, pattie_status> {
        Self::attach_memory(RingMemory::with_claim_format(
            capacity_frames,
            sample_rate,
            channels,
            memory_len,
        ))
    }

    fn attach_memory(mut memory: RingMemory) -> Result<Self, pattie_status> {
        let memory_len = memory.len();
        // SAFETY: a plain C struct of integers and pointers: all zeros is a valid value, set up by
        // the init call next.
        let mut view = Box::new(unsafe { MaybeUninit::<pattie_ring>::zeroed().assume_init() });
        // SAFETY: `view` is borrowed exclusively; the pointer and length describe `memory`, whose
        // heap buffer `Ring` keeps alive with the view.
        let status = unsafe { pattie_ring_attach(&mut *view, memory.as_mut_ptr(), memory_len) };
        if status != PATTIE_OK {
            return Err(status);
        }
        Ok(Ring { memory, view })
    }

    pub fn header(&self) -> &pattie_ring_header {
        self.memory.header()
    }

    /// The system side's private counters, which the app can't touch.
    pub fn system_counters(&self) -> RingCounters {
        RingCounters {
            capacity: self.view.capacity_frames,
            read: self.view.read_frames,
            gap: self.view.gap_frames,
            write: self.view.write_frames,
            overflow: self.view.overflow_frames,
        }
    }

    /// Whether the system side has written only inside the Ring's memory.
    pub fn guard_intact(&self) -> bool {
        self.memory.guard_intact()
    }

    pub fn app_header_mut(&mut self) -> &mut pattie_ring_header {
        self.memory.header_mut()
    }

    pub fn app_write(&mut self, samples: &[f32]) {
        self.memory.app_write(samples)
    }

    pub fn app_read(&mut self, count: usize) -> Vec<f32> {
        self.memory.app_read(count)
    }
}
