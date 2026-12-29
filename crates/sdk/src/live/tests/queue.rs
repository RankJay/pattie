//! A queue past one second, and frames split across pushes.

use super::*;
use std::time::{Duration, Instant};

#[test]
fn a_queue_past_one_second_drops_its_oldest_audio_back_to_the_target() {
    let (_backend, _mic, live) = setup();
    let older: Vec<f32> = vec![0.1; 30_000];
    let newer: Vec<f32> = vec![0.9; 20_000];

    live.push(&older);
    live.push(&newer);

    let stats = live.stats();
    assert_eq!(stats.queued_frames, target(&live) as u64);
    assert_eq!(stats.dropped_frames, 50_000 - target(&live) as u64);
    assert!(
        live.shared.lock().queue.iter().all(|&s| s == 0.9),
        "the newest stays"
    );
}

#[test]
fn a_queue_of_exactly_one_second_keeps_it_all_and_one_frame_more_drops() {
    let (_backend, _mic, live) = setup();

    live.push(&[0.5; 48_000]);
    let full = live.stats();
    live.push(&[0.5]);
    let past = live.stats();

    assert_eq!((full.queued_frames, full.dropped_frames), (48_000, 0));
    assert_eq!(past.queued_frames, target(&live) as u64);
    assert_eq!(past.dropped_frames, 48_001 - target(&live) as u64);
}
#[test]
fn a_stereo_queue_past_one_second_drops_whole_frames_back_to_the_target() {
    let (_backend, _mic, live, _) = setup_format(44_100, 2);
    let older: Vec<f32> = [0.1, -0.1].repeat(30_000);
    let newer: Vec<f32> = [0.9, -0.9].repeat(20_000);

    live.push(&older);
    live.push(&newer);

    let stats = live.stats();
    let target = target(&live);
    assert_eq!(
        stats.queued_frames, target as u64,
        "40 ms at 44.1 kHz on Windows"
    );
    assert_eq!(stats.dropped_frames, 50_000 - target as u64);
    let queue: Vec<f32> = live.shared.lock().queue.iter().copied().collect();
    assert_eq!(
        queue,
        [0.9, -0.9].repeat(target),
        "the newest, whole frames"
    );
}

#[test]
fn a_frame_split_across_pushes_counts_once_its_last_sample_arrives() {
    let (_backend, _mic, live, _) = setup_format(48_000, 2);

    let first = live.push(&[0.1, 0.2, 0.3]);
    let second = live.push(&[0.4]);

    assert_eq!((first, second), (1, 1));
    assert_eq!(live.stats().queued_frames, 2);
}

#[test]
fn push_bytes_holds_its_conversion_until_the_audio_is_queued() {
    // Else a push from another thread queues between the two, out of order.
    let (_backend, _mic, live) = setup();
    let converting = || live.converter.try_lock().is_err();

    let held = std::thread::scope(|scope| {
        let queue = live.shared.lock(); // the push converts, then waits for this
        scope.spawn(|| live.push_bytes(&[0; 1_920]));
        let give_up = Instant::now() + Duration::from_secs(5);
        while !converting() && Instant::now() < give_up {
            std::thread::yield_now();
        }
        std::thread::park_timeout(Duration::from_millis(20));
        let held = converting();
        drop(queue);
        held
    });

    assert!(held, "let go before the audio was queued");
}

#[test]
fn a_long_push_drops_what_queueing_it_all_first_would() {
    for channels in [1u16, 2, 6] {
        let (_backend, _mic, live, _) = setup_format(48_000, channels);
        let (limit, target) = (48_000, target(&live));
        let ch = usize::from(channels);
        // The queue as it was filled before: all of a push, then trimmed.
        let mut whole = VecDeque::new();
        let mut dropped = 0;
        let mut pushed = 0u16;
        // Around each edge: all of the queue going, or a sample of it staying;
        // and pushes that end partway through a frame.
        let mut kept_some = false;
        for samples in [
            ch * 7 + 1,
            ch * limit,
            ch * (limit - target),
            ch * target - 1,
            3,
            ch * (limit - target),
            1,
            ch * 3 * limit + 2,
            ch * (limit - 1),
            ch * limit + ch - 1,
            0,
            ch * 5 * limit,
        ] {
            let audio: Vec<f32> = (0..samples)
                .map(|_| {
                    pushed = pushed.wrapping_add(1);
                    f32::from(pushed)
                })
                .collect();
            let queued = whole.len();
            let before = queued / ch;
            whole.extend(&audio);
            let frames = whole.len() / ch;
            if frames > limit {
                whole.drain(..(frames - target) * ch);
                kept_some |= (frames - target) * ch < queued;
                dropped += (frames - target) as u64;
            }

            assert_eq!(live.push(&audio), frames - before);
            assert_eq!(live.stats().dropped_frames, dropped);
            assert!(live.shared.lock().queue == whole, "{samples} x{channels}");
        }
        assert!(kept_some, "no push left part of the queue: x{channels}");
    }
}

#[test]
fn a_long_push_leaves_the_queue_small() {
    let (_backend, _mic, live) = setup();

    live.push(&vec![0.5; 60 * 48_000]);

    let room = live.shared.lock().queue.capacity();
    assert!(room <= 2 * 48_000, "room for {room} samples");
}
