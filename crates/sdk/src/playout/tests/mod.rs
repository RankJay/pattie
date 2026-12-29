//! A Playout's tests: a Microphone on the Fake backend, driven by hand.
use super::*;
use crate::Device;
use crate::backend::FakeBackend;
use std::time::Duration;

/// A Microphone on a fresh Fake backend, a hand-driven playout on it, and the
/// Backend's lead.
#[expect(
    clippy::unwrap_used,
    reason = "a test helper: a failure should stop the test loudly"
)]
fn setup() -> (FakeBackend, Device, Playout, u64) {
    let backend = FakeBackend::new().unwrap();
    let lead = u64::from(backend.backend().lead_frames());
    let mic = Device::builder()
        .name("Agent Mic")
        .backend(backend.backend())
        .create()
        .unwrap();
    let playout = Playout::manual(mic.inner().clone(), AudioFormat::DEVICE).unwrap();
    (backend, mic, playout, lead)
}

/// A Microphone at `rate` with `channels`, and a hand-driven playout fed `input`.
#[expect(
    clippy::unwrap_used,
    reason = "a test helper: a failure should stop the test loudly"
)]
fn setup_from(input: AudioFormat, rate: u32, channels: u16) -> (FakeBackend, Device, Playout) {
    let backend = FakeBackend::new().unwrap();
    let mic = Device::builder()
        .name("Agent Mic")
        .format(rate, channels)
        .backend(backend.backend())
        .create()
        .unwrap();
    let playout = Playout::manual(mic.inner().clone(), input).unwrap();
    (backend, mic, playout)
}

/// As `setup`, but the Microphone and the playout have `channels` channels.
fn setup_with(channels: u16) -> (FakeBackend, Device, Playout) {
    let own = AudioFormat {
        channels,
        ..AudioFormat::DEVICE
    };
    setup_from(own, own.rate, channels)
}

mod convert;
mod interrupt;
mod later;
mod pieces;
mod push;
mod replies;
