//! read_timed: when the audio read was played, also after an Overflow.

use super::*;

contract_suite!(
    read_timed_says_when_the_first_frame_read_was_played,
    read_timed_with_nothing_read_gives_no_time,
    read_timed_counts_the_time_an_overflow_took,
    read_timed_is_right_for_a_second_reader_after_an_overflow,
);

fn read_timed_says_when_the_first_frame_read_was_played(backend: &dyn BackendUnderTest) {
    let speaker = builder(backend)
        .name("Agent Speaker")
        .kind(Kind::Speaker)
        .create()
        .unwrap();
    let mut rx = speaker.reader().unwrap();
    backend.system_write(speaker.id(), &[0.25; 480]);
    rx.read(&mut [0.0; 480]).unwrap();

    // One 10 ms packet, played by a pass between `from` and `to`: its first
    // frame went out 10 ms before the pass ended.
    let from = Instant::now();
    backend.system_write(speaker.id(), &[0.5; 480]);
    let to = Instant::now();
    let timed = rx
        .read_timed(&mut [0.0; 960], Instant::now() + Duration::from_secs(1))
        .unwrap();

    assert_eq!(timed.frames, 480);
    assert!(between(timed.first_at.unwrap(), from - TEN_MS, to - TEN_MS));
}

fn read_timed_with_nothing_read_gives_no_time(backend: &dyn BackendUnderTest) {
    let speaker = builder(backend)
        .name("Agent Speaker")
        .kind(Kind::Speaker)
        .create()
        .unwrap();
    let mut rx = speaker.reader().unwrap();
    backend.system_write(speaker.id(), &[0.25; 480]);
    rx.read(&mut [0.0; 480]).unwrap(); // the clock has a pass; nothing is left

    let timed = rx
        .read_timed(&mut [0.0; 480], Instant::now() + Duration::from_millis(30))
        .unwrap();

    assert_eq!(timed.frames, 0);
    assert!(timed.first_at.is_none());
}

/// How long `frames` last at 48 kHz.
fn lasting(frames: u32) -> Duration {
    Duration::from_secs(1) * frames / 48_000
}

fn read_timed_counts_the_time_an_overflow_took(backend: &dyn BackendUnderTest) {
    let speaker = builder(backend)
        .name("Agent Speaker")
        .kind(Kind::Speaker)
        .buffer_frames(1_024)
        .create()
        .unwrap();
    let mut rx = speaker.reader().unwrap();
    let mut read = |frames: usize| {
        let timed = rx.read_timed(&mut vec![0.0; frames], Instant::now());
        timed.unwrap().first_at.unwrap()
    };

    // The app stalls: the Ring fills, and the 100 ms after that overflows.
    let from = Instant::now();
    backend.system_write(speaker.id(), &[0.25; 1_024]);
    backend.system_write(speaker.id(), &[0.5; 4_800]);
    let to = Instant::now();
    let before_the_overflow = read(480);

    // 10 ms more arrives once there is room for it.
    let next_from = Instant::now();
    backend.system_write(speaker.id(), &[0.75; 480]);
    let next_to = Instant::now();
    let last_before_it = read(544);
    let after_it = read(480);

    let ago = lasting(1_024 + 4_800);
    assert!(between(before_the_overflow, from - ago, to - ago));
    let ago = lasting(544 + 4_800 + 480);
    assert!(between(last_before_it, next_from - ago, next_to - ago));
    assert!(between(after_it, next_from - TEN_MS, next_to - TEN_MS));
}

fn read_timed_is_right_for_a_second_reader_after_an_overflow(backend: &dyn BackendUnderTest) {
    let speaker = builder(backend)
        .name("Agent Speaker")
        .kind(Kind::Speaker)
        .buffer_frames(1_024)
        .create()
        .unwrap();
    backend.system_write(speaker.id(), &[0.25; 1_024]);
    backend.system_write(speaker.id(), &[0.5; 4_800]); // Overflow: the Ring is full
    let mut first = speaker.reader().unwrap();
    first.read(&mut [0.0; 1_024]).unwrap(); // everything from before it
    drop(first);

    let from = Instant::now();
    backend.system_write(speaker.id(), &[0.75; 480]);
    let to = Instant::now();
    let timed = speaker
        .reader()
        .unwrap()
        .read_timed(&mut [0.0; 480], Instant::now())
        .unwrap();

    assert!(between(timed.first_at.unwrap(), from - TEN_MS, to - TEN_MS));
}
