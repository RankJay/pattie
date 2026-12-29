//! A Device whose Ring lives in memory its connection lends, as on macOS (ADR 0032).

mod lending;

use lending::{Event, Events, LendingBackend};
use pattie::backend::FakeBackend;
use pattie::{Device, Error, abi};
use std::sync::Arc;

/// A Fake backend, and the same one lending all the memory it is asked for.
fn lending() -> (FakeBackend, Arc<LendingBackend>) {
    lending_only(Ok(usize::MAX))
}

fn lending_only(can_lend: Result<usize, Error>) -> (FakeBackend, Arc<LendingBackend>) {
    let fake = FakeBackend::new().unwrap();
    let backend = LendingBackend::new(fake.backend(), can_lend);
    (fake, backend)
}

#[test]
fn a_devices_audio_passes_through_the_memory_its_connection_lent() {
    let (fake, backend) = lending();
    let events = backend.events.clone();
    let mic = Device::builder()
        .name("Agent Mic")
        .backend(backend)
        .create()
        .unwrap();

    mic.writer().unwrap().write(&[0.5, 0.75]).unwrap();

    let lent = events.lock().unwrap().first().cloned();
    let Some(Event::Lent(start)) = lent else {
        panic!("no memory was asked for");
    };
    // SAFETY: the Device is live, so the memory is still lent; its two frames follow the
    // 192-byte header, and nothing writes them now.
    let frames = unsafe { *((start + 192) as *const [f32; 2]) };
    assert_eq!(frames, [0.5, 0.75]);
    assert_eq!(fake.system_read(mic.id(), 2), Some(vec![0.5, 0.75]));
}

#[test]
fn the_system_side_finds_the_devices_format_in_lent_memory() {
    let (_fake, backend) = lending();
    let events = backend.events.clone();

    let _mic = Device::builder()
        .name("Agent Mic")
        .format(96_000, 2)
        .backend(backend)
        .create()
        .unwrap();

    let lent = events.lock().unwrap().first().cloned();
    let Some(Event::Lent(start)) = lent else {
        panic!("no memory was asked for");
    };
    // SAFETY: the Device is live, so the memory is still lent; its header was filled in
    // before the create returned, and nothing writes to it now.
    let header = unsafe { &*(start as *const abi::RingHeader) };
    assert_eq!((header.sample_rate, header.channels), (96_000, 2));
}

#[test]
fn a_refused_create_gives_lent_memory_back_once_the_connection_has_closed() {
    let (_fake, backend) = lending();
    let events = backend.events.clone();

    let refused = Device::builder().name("").backend(backend).create();

    assert_eq!(refused.err(), Some(Error::BadName));
    assert_given_back_last(&events);
}

#[test]
fn a_removed_device_gives_lent_memory_back_once_its_connection_has_closed() {
    let (_fake, backend) = lending();
    let events = backend.events.clone();
    let mic = Device::builder()
        .name("Agent Mic")
        .backend(backend)
        .create()
        .unwrap();
    let writer = mic.writer().unwrap();

    drop(mic);
    let while_a_writer_lives = events.lock().unwrap().len();
    drop(writer);

    assert_eq!(while_a_writer_lives, 1, "only lent so far");
    assert_given_back_last(&events);
}

#[test]
fn lent_memory_too_small_for_the_ring_is_refused() {
    let (_fake, backend) = lending_only(Ok(16_384)); // 4,096 frames and a header need 16,576
    let events = backend.events.clone();

    let refused = Device::builder()
        .name("Agent Mic")
        .backend(backend)
        .create();

    assert_eq!(refused.err(), Some(Error::Protocol(abi::ERR_BAD_RING)));
    assert_given_back_last(&events);
}

#[test]
fn lent_memory_that_just_holds_the_ring_is_used() {
    // 4,096 frames of 4 bytes and a 192-byte header.
    let (_fake, backend) = lending_only(Ok(16_576));

    let mic = Device::builder()
        .name("Agent Mic")
        .backend(backend)
        .create();

    assert!(mic.is_ok(), "{:?}", mic.err());
}

#[test]
fn a_connection_that_cant_lend_the_memory_fails_the_create() {
    let (_fake, backend) = lending_only(Err(Error::System));
    let events = backend.events.clone();

    let refused = Device::builder()
        .name("Agent Mic")
        .backend(backend)
        .create();

    assert_eq!(refused.err(), Some(Error::System));
    assert_eq!(*events.lock().unwrap(), [Event::ConnectionClosed]);
}

/// The memory was lent, its connection closed, and only then was it given back, once.
fn assert_given_back_last(events: &Events) {
    let events = events.lock().unwrap();
    let Some(&Event::Lent(start)) = events.first() else {
        panic!("no memory was asked for");
    };
    assert_eq!(events[1..], [Event::ConnectionClosed, Event::Freed(start)]);
}
