//! Reconnecting, against a scripted stand-in for libpipewire (`stand_in/`).
#![expect(
    clippy::missing_safety_doc,
    reason = "the stand-in's functions are called only by the node, as libpipewire's are"
)]

mod away;
mod closing;
mod stand_in;

use super::*;
use crate::Device;
use stand_in::{Script, microphone};
use std::sync::atomic::AtomicU32;
use std::sync::mpsc::Receiver;

/// Far longer than a reconnect takes, for a busy machine.
const LONG: Duration = Duration::from_secs(10);

/// PipeWire going away twice in a row (a restart that crashes once): the second loss
/// came between the reconnect and the watcher noting it, which erased it, and the
/// Device stayed gone.
#[test]
fn a_loss_right_after_a_reconnect_is_reconnected_too() {
    let (_mic, script, connects) = microphone(2, 0);

    script.lose();

    assert_eq!(connects.recv_timeout(LONG), Ok(2));
    assert_eq!(connects.recv_timeout(LONG), Ok(3));
}

#[test]
fn a_refused_reconnect_is_tried_again() {
    let (_mic, script, connects) = microphone(0, 2);

    script.lose();

    assert_eq!(connects.recv_timeout(LONG), Ok(2));
    assert_eq!(connects.recv_timeout(LONG), Ok(3));
}
