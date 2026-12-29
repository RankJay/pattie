//! Pauses: nobody asks for a while, then recording goes on (ADR 0032).

use super::numbered;
use pattie_conformance::{Recording, Ring};

#[test]
fn a_recording_nobody_read_for_longer_than_it_keeps_goes_on_live() {
    let mut mic = Recording::of(Ring::new(1024));
    mic.ring.app_write(&numbered(1, 256));
    mic.read(0, 256);
    mic.ring.app_write(&numbered(257, 1000)); // through a sleep of an hour

    let heard = mic.read(172_800_000, 256);

    assert_eq!(heard, numbered(1001, 256));
    assert_eq!(mic.ring.header().gap_frames, 0);
}

#[test]
fn a_pause_longer_than_the_ring_holds_goes_on_live_without_a_gap() {
    for resumed_at in [1_025, 8_000, 16_000, 17_000] {
        let mut mic = Recording::of(Ring::new(1024));
        mic.ring.app_write(&numbered(1, 256));
        mic.read(0, 256);
        mic.ring.app_write(&numbered(257, resumed_at)); // the app went on; nobody read

        let heard = mic.read(u64::from(resumed_at), 256);

        assert_eq!(heard, numbered(resumed_at + 1, 256), "at {resumed_at}");
        assert_eq!(mic.ring.header().gap_frames, 0, "at {resumed_at}");
    }
}

#[test]
fn after_a_long_pause_every_recorder_hears_the_same_audio_again() {
    let mut mic = Recording::of(Ring::new(1024));
    mic.ring.app_write(&numbered(1, 256));
    mic.read(0, 256);
    mic.ring.app_write(&numbered(257, 1000));

    let zoom = mic.read(100_000, 256);
    let obs = mic.read(99_744, 512);

    assert_eq!(zoom, numbered(1001, 256));
    assert_eq!(obs, [vec![0.0; 256], zoom].concat());
}

/// One recorder, then a pause to `resumed_at` in which the app writes `written` frames: what
/// is heard then, and what a second recorder hears of the pause's first 256 frames.
fn across_a_pause(capacity: u32, written: u32, resumed_at: u32) -> (Vec<f32>, Vec<f32>) {
    let mut mic = Recording::of(Ring::new(capacity));
    mic.ring.app_write(&numbered(1, 256));
    mic.read(0, 256);
    mic.ring.app_write(&numbered(257, written));
    let heard = mic.read(u64::from(resumed_at), 256);
    (heard, mic.read(256, 256))
}

#[test]
fn a_pause_the_ring_just_holds_loses_nothing() {
    let silence = vec![0.0; 256];

    // 1,024 frames from the pause's start to the end of the read, then one more.
    let held = across_a_pause(1024, 1024, 1024);
    let too_long = across_a_pause(1024, 1024, 1025);

    assert_eq!(held, (numbered(1025, 256), numbered(257, 256)));
    assert_eq!(too_long, (numbered(1025, 256), silence));
}

#[test]
fn a_pause_the_buffer_just_holds_loses_nothing() {
    let silence = vec![0.0; 256];

    // The Ring holds far more; the buffer holds 16,384 frames.
    let held = across_a_pause(65_536, 20_000, 16_384);
    let too_long = across_a_pause(65_536, 20_000, 16_385);

    assert_eq!(held, (numbered(16_385, 256), numbered(257, 256)));
    assert_eq!(too_long, (numbered(20_001, 256), silence));
}

/// The Core can't tell this pause from an app that is late while one recorder is ahead of
/// another, so it counts as late (ADR 0032).
#[test]
fn audio_queued_before_a_short_pause_goes_to_the_time_it_was_due() {
    let mut mic = Recording::of(Ring::new(4096));
    mic.ring.app_write(&numbered(1, 256));
    mic.read(0, 256);
    mic.ring.app_write(&numbered(257, 960)); // the Lead, then the app waits for a read

    let heard = mic.read(2256, 256);
    let of_the_pause = mic.read(256, 960);

    assert_eq!(heard, [0.0; 256]);
    assert_eq!(of_the_pause, numbered(257, 960));
    assert_eq!(mic.ring.header().gap_frames, 1296);
}

#[test]
fn a_pause_of_one_frame_the_ring_cant_hold_goes_on_live() {
    let mut mic = Recording::of(Ring::new(1024));
    mic.ring.app_write(&numbered(1, 256));
    mic.read(0, 256);
    mic.ring.app_write(&numbered(257, 1024));

    let heard = mic.read(257, 1024);
    let before = mic.read(0, 256);

    assert_eq!(heard, numbered(257, 1024));
    assert_eq!(before, [0.0; 256]);
}
