//! A create the driver refuses: the session closes while the Ring and the
//! doorbell it was given still exist, as the driver may use both until then.
//! On Windows only: the order is the same code on every OS.
#![cfg(windows)]

use pattie::abi;
use pattie::backend::{Backend, Connection};
use pattie::{Device, Error};
use std::sync::{Arc, Mutex};
use windows_sys::Win32::Foundation::{GetHandleInformation, HANDLE};

/// Whether the doorbell was still open when the session closed, once it has.
type Seen = Arc<Mutex<Option<bool>>>;

struct Refusing(Seen);

impl Backend for Refusing {
    fn connect(&self) -> Result<Box<dyn Connection>, Error> {
        Ok(Box::new(RefusingConnection {
            seen: self.0.clone(),
            wake: None,
        }))
    }
}

struct RefusingConnection {
    seen: Seen,
    wake: Option<u64>,
}

impl Connection for RefusingConnection {
    fn send(&mut self, code: u32, input: &[u8], output: &mut [u8]) -> Result<usize, Error> {
        if code == abi::ioctl(abi::CMD_HELLO) {
            output.fill(0); // OK, then the version
            output[4..6].copy_from_slice(&abi::ABI_MAJOR.to_ne_bytes());
            return Ok(output.len());
        }
        let at = std::mem::offset_of!(abi::CreateDeviceRequest, wake_event);
        self.wake = Some(u64::from_ne_bytes(input[at..at + 8].try_into().unwrap()));
        Err(Error::System)
    }
}

impl Drop for RefusingConnection {
    fn drop(&mut self) {
        if let Some(wake) = self.wake {
            let mut flags = 0;
            // SAFETY: only asks about a handle value; for a closed one it fails.
            let open = unsafe { GetHandleInformation(wake as HANDLE, &mut flags) } != 0;
            *self.seen.lock().unwrap() = Some(open);
        }
    }
}

#[test]
fn a_refused_create_closes_the_session_before_the_doorbell() {
    let seen = Seen::default();

    let result = Device::builder()
        .name("Agent Mic")
        .backend(Arc::new(Refusing(seen.clone())))
        .create();

    assert_eq!(result.err(), Some(Error::System));
    assert_eq!(*seen.lock().unwrap(), Some(true));
}
