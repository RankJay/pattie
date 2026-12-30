//! What only the macOS doorbell must do: ring from outside the app's own view of it.
//! What every doorbell must do is in `os/doorbell/mod.rs`.

use super::*;
use std::ffi::c_int;

const LONG: Duration = Duration::from_secs(10);

unsafe extern "C" {
    /// `<mach/mach_vm.h>`: maps memory a second time.
    fn mach_vm_remap(
        target: libc::mach_port_t,
        address: *mut u64,
        size: u64,
        mask: u64,
        flags: c_int,
        source: libc::mach_port_t,
        source_address: u64,
        copy: c_int,
        current_access: *mut c_int,
        most_access: *mut c_int,
        inheritance: u32,
    ) -> c_int;
}

/// A second address for the memory at `raw`, as the Plug-in has one of its own.
fn second_view(raw: u64) -> u64 {
    const ANYWHERE: c_int = 1;
    const INHERIT_NONE: u32 = 2;
    let page = 16_384;
    let (mut view, mut current, mut most) = (0, 0, 0);
    let me = memory::this_process();
    // SAFETY: remaps a live page of this process; the rest are out-parameters.
    let failed = unsafe {
        mach_vm_remap(
            me,
            &raw mut view,
            page,
            0,
            ANYWHERE,
            me,
            raw,
            0,
            &raw mut current,
            &raw mut most,
            INHERIT_NONE,
        )
    };
    assert_eq!(failed, 0);
    view
}

/// Nothing says a thread sleeps in this very call, so this gives it time. If it was too
/// little, the test is an easier one, and still passes.
fn let_the_waiter_sleep() {
    #[expect(clippy::disallowed_methods, reason = "no state to wait for")]
    std::thread::sleep(Duration::from_millis(50));
}

#[test]
fn a_ring_through_another_view_of_the_memory_wakes_a_sleeping_waiter() {
    let bell = Bell::new().unwrap();
    let view = second_view(bell.raw());
    assert_ne!(view, bell.raw());
    std::thread::scope(|s| {
        s.spawn(|| {
            let_the_waiter_sleep();
            // SAFETY: another view of a live bell's number.
            unsafe { ring_raw(view) };
        });
        let start = Instant::now();
        assert!(bell.wait(Some(LONG)));
        assert!(start.elapsed() < LONG / 2);
    });
}

#[test]
fn a_ring_from_another_process_wakes_a_sleeping_waiter() {
    let bell = Bell::new().unwrap();
    // SAFETY: the child only sleeps, rings and exits, none of which needs a lock
    // another thread could have held at the fork.
    let child = unsafe { libc::fork() };
    assert!(child >= 0);
    if child == 0 {
        let_the_waiter_sleep();
        bell.ring();
        // SAFETY: ends the child without running the test harness's exit code.
        unsafe { libc::_exit(0) };
    }
    let start = Instant::now();
    let rung = bell.wait(Some(LONG));
    let mut status = 0;
    // SAFETY: our own child, and a live out-parameter.
    unsafe { libc::waitpid(child, &raw mut status, 0) };
    assert!(rung);
    assert!(start.elapsed() < LONG / 2);
}

/// Python's `subprocess` forks. A waiter may be asleep then, and Devices beside its own
/// may have come and gone, which is what once let the kernel move it to other memory.
#[test]
fn a_waiter_asleep_while_the_app_forks_still_wakes() {
    let (before, bell, after) = (Bell::new(), Bell::new().unwrap(), Bell::new());
    bell.wait(Some(Duration::ZERO)); // the kernel gives joined pages memory at the first touch
    drop((before, after));
    std::thread::scope(|s| {
        let waiter = s.spawn(|| bell.wait(Some(LONG)));
        let_the_waiter_sleep();
        // SAFETY: the child only exits.
        let child = unsafe { libc::fork() };
        if child == 0 {
            // SAFETY: ends the child without running the test harness's exit code.
            unsafe { libc::_exit(0) };
        }
        assert!(child > 0);
        // SAFETY: our own child; its status isn't wanted.
        unsafe { libc::waitpid(child, ptr::null_mut(), 0) };

        let rung = Instant::now();
        bell.ring();
        assert!(waiter.join().unwrap());
        assert!(rung.elapsed() < LONG / 2);
    });
}

#[test]
fn a_call_this_macos_does_not_have_is_none_not_a_crash() {
    assert!(calls::symbol(c"os_sync_no_such_call").is_none());
}
