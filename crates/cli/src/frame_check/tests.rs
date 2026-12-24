use super::*;

fn frames(numbers: impl IntoIterator<Item = Option<u64>>, channels: usize) -> Vec<Vec<f32>> {
    numbers
        .into_iter()
        .map(|n| {
            let mut frame = vec![0.0; channels];
            if let Some(n) = n {
                encode(n, &mut frame);
            }
            frame
        })
        .collect()
}

fn check(numbers: impl IntoIterator<Item = Option<u64>>, channels: usize) -> (Integrity, Vec<u64>) {
    let mut checker = Checker::new(channels);
    let seen = frames(numbers, channels)
        .iter()
        .filter_map(|f| checker.take(f))
        .collect();
    (checker.integrity, seen)
}

#[test]
fn round_trips_every_number_in_range() {
    for n in [0, 1, 4095, 4096, 123_456, (1 << 24) - 1] {
        let mut frame = [0.0; 8];
        encode(n, &mut frame);
        assert_eq!(decode(&frame), Decoded::Number(n));
        assert!(frame[2..].iter().all(|&s| s == 0.0));
    }
    let mut mono = [0.0];
    encode(5000, &mut mono);
    assert_eq!(decode(&mono), Decoded::Number(5000 % 4096));
}

#[test]
fn silence_and_scaled_samples_are_not_numbers() {
    assert_eq!(decode(&[0.0, 0.0]), Decoded::Silence);
    let mut frame = [0.0; 2];
    encode(1000, &mut frame);
    frame.iter_mut().for_each(|s| *s *= 0.9); // a volume change
    assert_eq!(decode(&frame), Decoded::Garbled);
}

#[test]
fn an_unbroken_stream_counts_every_frame_in_order() {
    let (integrity, seen) = check((100..1100).map(Some), 2);
    assert_eq!(
        integrity,
        Integrity {
            in_order: 999,
            ..Integrity::default()
        }
    );
    assert_eq!(seen, (100..1100).collect::<Vec<_>>());
}

#[test]
fn leading_silence_does_not_count() {
    let numbers = [None, None].into_iter().chain((0..10).map(Some));
    let (integrity, _) = check(numbers, 2);
    assert_eq!(
        integrity,
        Integrity {
            in_order: 9,
            ..Integrity::default()
        }
    );
}

#[test]
fn a_lost_packet_is_one_skip_of_its_frames() {
    let numbers = (0..480).chain(960..1440).map(Some);
    let (integrity, seen) = check(numbers, 2);
    assert_eq!((integrity.skips, integrity.skipped_frames), (1, 480));
    assert_eq!(integrity.in_order, 958);
    assert_eq!(seen.last(), Some(&1439));
}

#[test]
fn a_skip_is_counted_in_full_up_to_half_the_numbers_there_are() {
    let half = 1 << 23; // of the 2^24 a stereo stream has
    let (integrity, _) = check([0, half].map(Some), 2);
    assert_eq!((integrity.skips, integrity.skipped_frames), (1, half - 1));
}

#[test]
fn garbled_frames_count_once_the_numbers_have_begun() {
    let mut checker = Checker::new(2);
    for frame in [[0.7, 0.7], [1.0 / SCALE; 2], [0.7, 0.7], [0.7, 0.7]] {
        checker.take(&frame);
    }
    assert_eq!(checker.integrity.garbled_frames, 2);
}

#[test]
fn a_packet_played_twice_is_one_repeat() {
    let numbers = (0..960).chain(480..1440).map(Some);
    let mut checker = Checker::new(2);
    for f in frames(numbers.clone(), 2) {
        checker.take(&f);
    }
    assert_eq!(checker.breaks, vec![(960, -480)]);
    let (integrity, seen) = check(numbers, 2);
    assert_eq!((integrity.repeats, integrity.repeated_frames), (1, 480));
    assert_eq!(seen[960], 480);
}

#[test]
fn silence_between_numbers_is_counted_apart_from_skips() {
    // Lost and replaced by silence: a silence and a skip.
    let lost = (0..480)
        .map(Some)
        .chain([None; 480])
        .chain((960..1000).map(Some));
    let (integrity, _) = check(lost, 2);
    assert_eq!((integrity.silences, integrity.silent_frames), (1, 480));
    assert_eq!((integrity.skips, integrity.skipped_frames), (1, 480));
    // Late, with silence in its place: a silence and no skip.
    let late = (0..480)
        .map(Some)
        .chain([None; 480])
        .chain((480..520).map(Some));
    let (integrity, _) = check(late, 2);
    assert_eq!((integrity.silences, integrity.skips), (1, 0));
}

#[test]
fn trailing_silence_does_not_count() {
    let numbers = (0..10).map(Some).chain([None; 100]);
    let (integrity, _) = check(numbers, 2);
    assert_eq!(integrity.silences, 0);
}

#[test]
fn numbers_unwrap_past_the_modulus() {
    let start = (1 << 24) - 5;
    let (integrity, seen) = check((start..start + 10).map(Some), 2);
    assert_eq!(integrity.in_order, 9);
    assert_eq!(seen.last(), Some(&(start + 9)));
    let (integrity, seen) = check((4090..4100).map(Some), 1);
    assert_eq!(integrity.in_order, 9);
    assert_eq!(seen.last(), Some(&4099));
}

#[test]
fn numbers_unwrap_wrap_after_wrap() {
    // Mono numbers wrap every 4096 frames: 85 ms at 48 kHz.
    let (integrity, seen) = check((0..3 * 4096).map(Some), 1);
    assert_eq!(integrity.in_order, 3 * 4096 - 1);
    assert_eq!(seen.last(), Some(&(3 * 4096 - 1)));
}

#[test]
fn play_time_comes_from_the_last_clock_sample_before() {
    let clock = [
        ClockSample {
            qpc_hns: 1_000_000,
            frames: 0,
        },
        ClockSample {
            qpc_hns: 2_000_500,
            frames: 4800,
        }, // 100 ms of frames in 100.05 ms: the two disagree on when a frame plays
    ];
    // Frame 4800 + 48 at 48 kHz is 1 ms after the second sample.
    assert_eq!(
        wasapi_play_hns(&clock, 4848, 2_500_000, 48_000),
        Some(2_010_500.0)
    );
    // Before the second sample, the first one is used.
    assert_eq!(
        wasapi_play_hns(&clock, 48, 1_500_000, 48_000),
        Some(1_010_000.0)
    );
    // Before any sample, the first one still is.
    assert_eq!(wasapi_play_hns(&clock, 0, 0, 48_000), Some(1_000_000.0));
    assert_eq!(wasapi_play_hns(&[], 0, 0, 48_000), None);
}

#[test]
fn offsets_are_signed_milliseconds_from_play_time() {
    let clock = [ClockSample {
        qpc_hns: 1_000_000,
        frames: 0,
    }];
    let arrivals = [Arrival {
        frame: 480,
        stamped_hns: 1_020_000,
        delivered_hns: 950_000,
    }];
    // Frame 480 plays at 1_100_000 (10 ms in): stamped 8 ms early, delivered 15 ms early.
    let (stamped, delivered) = offsets_ms(&clock, &arrivals, 48_000);
    assert_eq!(stamped, vec![-8.0]);
    assert_eq!(delivered, vec![-15.0]);
}
