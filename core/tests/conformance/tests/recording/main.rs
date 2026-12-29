//! The Recording buffer: what each app recording one Microphone hears (ADR 0032).

use pattie_conformance::{Recording, Ring};

mod pauses;
mod random_reads;

/// Frames `first` on, each its own number: never zero, so silence stands out.
fn numbered(first: u32, count: u32) -> Vec<f32> {
    (first..first + count).map(|n| n as f32).collect()
}

#[test]
fn two_recorders_with_different_buffer_sizes_hear_the_same_audio() {
    let mut mic = Recording::of(Ring::new(1024));

    mic.ring.app_write(&numbered(1, 256));
    let zoom_first = mic.read(0, 256);
    mic.ring.app_write(&numbered(257, 256));
    let zoom_second = mic.read(256, 256);
    let obs = mic.read(0, 512);

    assert_eq!([zoom_first, zoom_second].concat(), numbered(1, 512));
    assert_eq!(obs, numbered(1, 512));
}

#[test]
fn audio_the_app_was_late_with_is_the_same_silence_for_every_recorder_and_one_gap() {
    let mut mic = Recording::of(Ring::new(1024));
    mic.ring.app_write(&numbered(1, 300));

    let zoom = mic.read(0, 480);
    mic.ring.app_write(&numbered(301, 180)); // too late for the recorders
    let obs = mic.read(0, 480);

    assert_eq!(zoom, [numbered(1, 300), vec![0.0; 180]].concat());
    assert_eq!(obs, zoom);
    assert_eq!(mic.ring.header().gap_frames, 180);
}

#[test]
fn the_first_recorder_starts_close_to_live() {
    let mut mic = Recording::of(Ring::new(1024));
    mic.ring.app_write(&numbered(1, 1000)); // written while nobody recorded

    let heard = mic.read(0, 256);

    assert_eq!(heard, numbered(745, 256));
}

#[test]
fn a_recording_starts_at_whatever_time_its_first_recorder_asks_for() {
    let mut mic = Recording::of(Ring::new(1024));
    mic.ring.app_write(&numbered(1, 256));

    let heard = mic.read(5_000_000_000, 256);

    assert_eq!(heard, numbered(1, 256));
    assert_eq!(mic.ring.header().gap_frames, 0);
}

#[test]
fn a_recorder_hears_silence_for_audio_from_before_the_recording() {
    let mut mic = Recording::of(Ring::new(1024));
    mic.ring.app_write(&numbered(1, 256));
    mic.read(1000, 256);

    let joined = mic.read(900, 256);

    assert_eq!(joined, [vec![0.0; 100], numbered(1, 156)].concat());
}

#[test]
fn a_recorder_hears_silence_for_audio_too_old_to_be_kept() {
    let mut mic = Recording::of(Ring::new(1024));
    for pass in 0..65 {
        mic.ring.app_write(&numbered(pass * 256 + 1, 256));
        mic.read(u64::from(pass) * 256, 256); // 16,640 frames in all: 256 more than are kept
    }

    let late = mic.read(100, 256);

    assert_eq!(late, [vec![0.0; 156], numbered(257, 100)].concat());
}

#[test]
fn a_recorder_may_ask_for_more_at_once_than_is_kept() {
    let mut mic = Recording::of(Ring::new(65_536));
    mic.ring.app_write(&numbered(1, 40_000));

    let heard = mic.read(0, 40_000);

    assert_eq!(heard, numbered(1, 40_000));
}

#[test]
fn a_new_recording_plays_nothing_of_the_one_before() {
    let mut mic = Recording::of(Ring::new(1024));
    mic.ring.app_write(&numbered(1, 256));
    mic.read(0, 256);

    mic.start();
    mic.ring.app_write(&numbered(257, 256));
    let heard = [mic.read(256, 256), mic.read(0, 256)];

    assert_eq!(heard, [numbered(257, 256), vec![0.0; 256]]);
}

#[test]
fn a_recording_may_start_below_time_zero_and_cross_it() {
    let mut mic = Recording::of(Ring::new(1024));
    let below = 0u64.wrapping_sub(256);
    mic.ring.app_write(&numbered(1, 256));
    let zoom_below = mic.read(below, 256);
    mic.ring.app_write(&numbered(257, 256));
    let zoom_above = mic.read(0, 256);

    let obs = mic.read(below, 512);

    assert_eq!([zoom_below, zoom_above].concat(), numbered(1, 512));
    assert_eq!(obs, numbered(1, 512));
}

#[test]
fn a_recorder_ahead_of_another_takes_nothing_from_it_when_the_app_is_late() {
    let mut mic = Recording::of(Ring::new(1024));
    mic.ring.app_write(&numbered(1, 256));
    mic.read(0, 256);
    mic.ring.app_write(&numbered(257, 200));

    let ahead = mic.read(512, 256);
    let behind = mic.read(0, 512);

    assert_eq!(ahead, [0.0; 256]);
    assert_eq!(behind, [numbered(1, 456), vec![0.0; 56]].concat());
    assert_eq!(mic.ring.header().gap_frames, 312);
}

#[test]
fn a_read_that_wraps_by_one_frame_keeps_it() {
    let mut mic = Recording::of(Ring::new(1024));
    for pass in 0..150 {
        mic.ring.app_write(&numbered(pass * 113 + 1, 113)); // 145 passes end at frame 16,385

        let heard = mic.read(u64::from(pass) * 113, 113);

        assert_eq!(heard, numbered(pass * 113 + 1, 113), "pass {pass}");
    }
}

#[test]
fn a_read_longer_than_the_ring_is_no_pause() {
    let mut mic = Recording::of(Ring::new(1024));
    mic.ring.app_write(&numbered(1, 256));
    mic.read(0, 256);
    mic.ring.app_write(&numbered(257, 1000));

    let heard = mic.read(256, 1280);
    let before = mic.read(0, 256);

    assert_eq!(heard, [numbered(257, 1000), vec![0.0; 280]].concat());
    assert_eq!(before, numbered(1, 256));
    assert_eq!(mic.ring.header().gap_frames, 280);
}

#[test]
fn a_read_of_nothing_starts_no_recording() {
    let mut mic = Recording::of(Ring::new(1024));
    mic.ring.app_write(&numbered(1, 256));

    mic.read(5000, 0);
    let heard = mic.read(0, 256);

    assert_eq!(heard, numbered(1, 256));
}

#[test]
fn a_stereo_recorder_hears_silence_then_audio_in_the_right_places() {
    let mut mic = Recording::of(Ring::with_format(65_536, 48_000, 2));
    mic.ring.app_write(&numbered(1, 2 * 20_000));

    let heard = mic.read(1000, 20_000); // more than is kept, so read in two parts
    let joined = mic.read(20_900, 100);
    let early = mic.read(4_500, 200); // the oldest frame kept is 21,000 - 16,384 = 4,616

    assert_eq!(heard, numbered(1, 40_000));
    assert_eq!(joined, numbered(39_801, 200));
    assert_eq!(early, [vec![0.0; 232], numbered(7_233, 168)].concat());
}
