//! A system side that starts over on a Ring in use, as macOS's audio service does when it
//! restarts (ADR 0032): the counters go on from where the last one stopped.

use super::*;

#[test]
fn a_speaker_ring_attached_again_goes_on_from_where_its_last_system_side_stopped() {
    let mut ring = Ring::new(256);
    ring.system_write(&[0.25; 200]);
    ring.app_read(200);

    ring.system_restarts_writing();
    ring.system_write(&[0.5, 0.75]);

    assert_eq!(ring.app_read(2), [0.5, 0.75]);
}

#[test]
fn a_speaker_ring_attached_again_keeps_its_overflow_count() {
    let mut ring = Ring::new(256);
    ring.system_write(&[0.25; 300]); // 44 more than fit

    ring.system_restarts_writing();
    ring.system_write(&[0.5; 10]); // still full

    assert_eq!(ring.header().overflow_frames, 54);
}

#[test]
fn a_microphone_ring_attached_again_plays_each_frame_once() {
    let mut ring = Ring::new(256);
    ring.app_write(&[0.25; 200]);
    ring.system_read(&mut [0.0; 200]);
    ring.app_write(&[0.5, 0.75]);

    ring.system_restarts_reading();
    let mut out = [9.0f32; 2];
    ring.system_read(&mut out);

    assert_eq!(out, [0.5, 0.75]);
}

#[test]
fn a_microphone_ring_attached_again_keeps_its_gap_count() {
    let mut ring = Ring::new(256);
    ring.system_read(&mut [0.0; 30]);

    ring.system_restarts_reading();
    ring.system_read(&mut [0.0; 12]);

    assert_eq!(ring.header().gap_frames, 42);
}
