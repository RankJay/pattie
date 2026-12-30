//! The memory the doorbell's number is in: a page made to be shared between processes,
//! as the Plug-in will make it.
//!
//! The kernel finds a sleeper by the memory object behind its address. It may join an
//! ordinary `mmap` page to its neighbour, and then give it a new object when the app
//! forks: a waiter asleep across the fork would never wake. It leaves an object made
//! as a memory entry alone.

use crate::Error;
use std::ffi::c_int;
use std::ptr::{self, NonNull};
use std::sync::atomic::AtomicU32;

/// `<mach/memory_object_types.h>`: make new memory, not a handle on some there is.
const MAP_MEM_NAMED_CREATE: c_int = 0x02_0000;

unsafe extern "C" {
    // <mach/mach_vm.h> and <mach/mach_port.h>; the libc crate hasn't got these.
    fn mach_make_memory_entry_64(
        task: libc::vm_map_t,
        size: *mut u64,
        offset: u64,
        permission: c_int,
        entry: *mut libc::mach_port_t,
        parent: libc::mach_port_t,
    ) -> c_int;
    fn mach_vm_deallocate(task: libc::vm_map_t, address: u64, size: u64) -> c_int;
    fn mach_port_deallocate(task: libc::mach_port_t, name: libc::mach_port_t) -> c_int;
}

/// One page of shared memory, zeroed, with a number at its start.
#[derive(Debug)]
pub(super) struct SharedNumber {
    number: NonNull<AtomicU32>,
    bytes: u64,
}

// SAFETY: the memory is this value's until it drops, and only used atomically.
unsafe impl Send for SharedNumber {}
// SAFETY: as above.
unsafe impl Sync for SharedNumber {}

#[expect(
    deprecated,
    reason = "libc points to the mach2 crate; one call needs no crate"
)]
pub(super) fn this_process() -> libc::mach_port_t {
    // SAFETY: this process's own port, set before any code of ours runs.
    unsafe { libc::mach_task_self() }
}

fn ok(code: c_int) -> Result<(), Error> {
    if code == libc::KERN_SUCCESS {
        Ok(())
    } else {
        Err(Error::Os(code))
    }
}

impl SharedNumber {
    pub(super) fn new() -> Result<SharedNumber, Error> {
        let access = libc::VM_PROT_READ | libc::VM_PROT_WRITE;
        let me = this_process();
        let mut bytes = size_of::<AtomicU32>() as u64; // rounded up to a page
        let mut entry = 0;
        // SAFETY: two live out-parameters; no parent entry.
        ok(unsafe {
            mach_make_memory_entry_64(
                me,
                &raw mut bytes,
                0,
                MAP_MEM_NAMED_CREATE | access,
                &raw mut entry,
                0,
            )
        })?;
        let mapped = map(entry, bytes, access);
        // SAFETY: our own right to the entry, given back once; the mapping keeps the memory.
        unsafe { mach_port_deallocate(me, entry) };
        let number = usize::try_from(mapped?).unwrap_or(0);
        let number = NonNull::new(ptr::with_exposed_provenance_mut(number)).ok_or(Error::Os(0))?;
        Ok(SharedNumber { number, bytes })
    }

    pub(super) fn address(&self) -> u64 {
        self.number.as_ptr().expose_provenance() as u64
    }

    pub(super) fn get(&self) -> &AtomicU32 {
        // SAFETY: mapped in `new` until this value drops, and only used atomically.
        unsafe { self.number.as_ref() }
    }
}

/// The address `entry`'s memory is mapped at, shared with any child process.
#[expect(
    deprecated,
    reason = "libc points to the mach2 crate; one call needs no crate"
)]
fn map(entry: libc::mach_port_t, bytes: u64, access: c_int) -> Result<u64, Error> {
    let mut address = 0;
    // SAFETY: a live out-parameter; the kernel picks the address.
    ok(unsafe {
        libc::mach_vm_map(
            this_process(),
            &raw mut address,
            bytes,
            0,
            libc::VM_FLAGS_ANYWHERE,
            entry,
            0,
            0, // the memory itself, not a copy
            access,
            access,
            libc::VM_INHERIT_SHARE.unsigned_abs(),
        )
    })?;
    Ok(address)
}

impl Drop for SharedNumber {
    fn drop(&mut self) {
        // SAFETY: mapped in `new`, unmapped once.
        unsafe { mach_vm_deallocate(this_process(), self.address(), self.bytes) };
    }
}
