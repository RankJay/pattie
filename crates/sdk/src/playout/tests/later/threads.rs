//! Converting while other threads take audio and interrupt.

use super::*;

/// The system may take more between a pass's look at the Ring and its write: what
/// goes in is what was converted for it, with no silence or lost audio between.
#[test]
fn the_system_taking_audio_during_a_pass_leaves_no_hole() {
    let (backend, mic, playout) = setup_from(format(48_000, 1, I16), 48_000, 1);
    let sample = |i: usize| i16::try_from(1 + i % 30_000).unwrap();
    let frames = 480_000;
    let bytes: Vec<u8> = (0..frames).flat_map(|i| sample(i).to_le_bytes()).collect();
    playout.push_bytes(&bytes);

    let heard = std::thread::scope(|scope| {
        let system = scope.spawn(|| {
            let (mut heard, mut random) = (Vec::new(), Random(3));
            let give_up = Instant::now() + Duration::from_secs(20);
            while heard.len() < frames {
                assert!(Instant::now() < give_up, "{} frames came", heard.len());
                let there = usize::try_from(mic.stats().buffered_frames).unwrap();
                let take = there.min(1 + random.below(200)).min(frames - heard.len());
                if take > 0 {
                    heard.extend(backend.system_read(mic.id(), take).unwrap());
                }
            }
            heard
        });
        while !system.is_finished() {
            playout.pump();
        }
        system.join().unwrap()
    });

    let first_wrong = (0..frames).find(|&i| heard[i] != f32::from(sample(i)) / 32_768.0);
    assert_eq!(first_wrong, None);
}

#[test]
fn interrupts_while_the_real_feeder_converts_leave_nothing_behind() {
    let (backend, mic, playout) = setup_from(PCM_24K, 48_000, 1);
    let inner = mic.inner().clone();
    drop(playout); // gives the writer slot back
    let playout = Playout::start(inner, PCM_24K).unwrap();
    let mut random = Random(11);
    let long = random.audio(PCM_24K, 2 * 24_000 * 5 + 1);
    let done = AtomicBool::new(false);

    let wrong = std::thread::scope(|scope| {
        scope.spawn(|| {
            while !done.load(Ordering::Acquire) {
                backend.system_read(mic.id(), 480);
            }
        });
        let wrong = (0..500).find_map(|_| {
            let queued = playout.push_bytes(&long);
            for _ in 0..random.below(4_000) {
                std::hint::spin_loop();
            }
            let cut = playout.interrupt();
            let right = queued == 240_000
                && cut.discarded_frames + cut.heard_frames <= 240_000
                && playout.queued_frames() == 0;
            (!right).then_some((queued, cut))
        });
        done.store(true, Ordering::Release);
        wrong
    });

    assert_eq!(wrong, None);
}
