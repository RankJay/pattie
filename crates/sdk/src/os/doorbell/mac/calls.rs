//! Apple's "wait on address" calls, looked up while running: they came with macOS
//! 14.4, and an app linked to them wouldn't even start on an older one.

use std::ffi::{CStr, c_int, c_void};
use std::ptr;
use std::sync::OnceLock;
use std::sync::atomic::AtomicU32;
use std::time::Duration;

type Wait = unsafe extern "C" fn(*mut c_void, u64, usize, u32) -> c_int;
type WaitWithTimeout = unsafe extern "C" fn(*mut c_void, u64, usize, u32, u32, u64) -> c_int;
type Wake = unsafe extern "C" fn(*mut c_void, usize, u32) -> c_int;

#[derive(Debug)]
pub(super) struct Calls {
    wait: Wait,
    wait_with_timeout: WaitWithTimeout,
    wake_any: Wake,
}

/// The calls, or `None` on a macOS without them. Looked up once.
pub(super) fn find() -> Option<&'static Calls> {
    static CALLS: OnceLock<Option<Calls>> = OnceLock::new();
    CALLS.get_or_init(look_up).as_ref()
}

fn look_up() -> Option<Calls> {
    let wait = symbol(c"os_sync_wait_on_address")?;
    let wait_with_timeout = symbol(c"os_sync_wait_on_address_with_timeout")?;
    let wake_any = symbol(c"os_sync_wake_by_address_any")?;
    Some(Calls {
        // SAFETY: the type <os/os_sync_wait_on_address.h> declares for it.
        wait: unsafe { std::mem::transmute::<*mut c_void, Wait>(wait) },
        // SAFETY: as above.
        wait_with_timeout: unsafe {
            std::mem::transmute::<*mut c_void, WaitWithTimeout>(wait_with_timeout)
        },
        // SAFETY: as above.
        wake_any: unsafe { std::mem::transmute::<*mut c_void, Wake>(wake_any) },
    })
}

/// The address of a function in a library this process has loaded.
pub(super) fn symbol(name: &CStr) -> Option<*mut c_void> {
    // SAFETY: a NUL-terminated name; null when there is none.
    let address = unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) };
    (!address.is_null()).then_some(address)
}

impl Calls {
    /// Sleeps while `number` is `value`, until woken or `timeout` (not zero) passes:
    /// true if woken, or if the number was another already.
    pub(super) fn sleep_while(
        &self,
        number: &AtomicU32,
        value: u32,
        timeout: Option<Duration>,
    ) -> bool {
        let (address, value) = (number.as_ptr().cast(), u64::from(value));
        let shared = libc::OS_SYNC_WAIT_ON_ADDRESS_SHARED;
        let woken = match timeout {
            // SAFETY: a live number of the size given.
            None => unsafe { (self.wait)(address, value, size_of::<u32>(), shared) },
            Some(timeout) => {
                let ns = u64::try_from(timeout.as_nanos()).unwrap_or(u64::MAX);
                let clock = libc::OS_CLOCK_MACH_ABSOLUTE_TIME;
                // SAFETY: as above.
                unsafe {
                    (self.wait_with_timeout)(address, value, size_of::<u32>(), shared, clock, ns)
                }
            }
        };
        woken >= 0
    }

    /// Wakes one sleeper on `number`, in whichever process. With none it does nothing.
    pub(super) fn wake_one(&self, number: &AtomicU32) {
        let address = ptr::from_ref(number).cast_mut().cast();
        let shared = libc::OS_SYNC_WAKE_BY_ADDRESS_SHARED;
        // SAFETY: a live number of the size given; the kernel only looks its address up.
        unsafe { (self.wake_any)(address, size_of::<u32>(), shared) };
    }
}
