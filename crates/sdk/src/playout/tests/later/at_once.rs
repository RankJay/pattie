//! A long push against the same one converted in the push itself.

use super::super::super::piece::Piece;
use super::*;

/// Pushes `bytes` converted at once, whatever their length: how every
/// `push_bytes` worked before long ones were left to the feeder.
fn push_at_once(playout: &Playout, reply: Option<&str>, bytes: &[u8]) -> usize {
    let mut input = playout.input.lock().unwrap();
    if !bytes.is_empty() && input.reply.as_deref() != reply {
        input.converter.drop_split_frame();
        input.reply = reply.map(str::to_owned);
    }
    let samples = input.converter.samples(bytes);
    playout.push_piece(reply, samples.into())
}

/// The same calls on two playouts, one of which converts in its pushes: long and
/// short pushes of bytes and floats, split samples and frames, keys that change in
/// a backlog, interrupts, and the system taking what it likes.
#[test]
fn a_long_push_differs_in_nothing_from_one_converted_at_once() {
    for (seed, input, rate, channels) in [
        (1, PCM_24K, 48_000, 1),
        (2, format(24_000, 1, I16), 48_000, 2),
        (3, format(44_100, 8, F32), 96_000, 8),
        (4, format(44_100, 2, I16), 48_000, 1),
        (5, format(8_000, 1, MuLaw), 48_000, 1),
        (6, format(96_000, 3, F32), 44_100, 3),
        (7, format(48_000, 2, I16), 48_000, 2),
        (8, format(48_000, 1, F32), 48_000, 1),
    ] {
        let (backend, mic, playout) = setup_from(input, rate, channels);
        let (other_backend, other_mic, at_once) = setup_from(input, rate, channels);
        let mut random = Random(seed);
        let tenth = playout.input.lock().unwrap().converter.input_bytes(100);
        let (mut long, mut cuts) = (0, 0);
        for step in 0..600 {
            let name = format!("{input:?}, step {step}");
            let reply = [None, Some("a"), Some("a"), Some("b")][random.below(4)];
            match random.below(20) {
                0..4 => {
                    let len = [7, tenth / 5, tenth + 1, 9 * tenth][random.below(4)];
                    let len = 1 + random.below(len);
                    let bytes = random.audio(input, len);
                    long += usize::from(len > tenth);
                    let queued = push(&playout, reply, &bytes);
                    assert_eq!(queued, push_at_once(&at_once, reply, &bytes), "{name}");
                }
                4 => {
                    let samples = vec![0.25; random.below(1_500)];
                    let push = |playout: &Playout| match reply {
                        Some(reply) => playout.push_reply(reply, &samples),
                        None => playout.push(&samples),
                    };
                    assert_eq!(push(&playout), push(&at_once), "{name}");
                }
                5 if random.below(3) == 0 => {
                    let cut = playout.interrupt();
                    cuts += usize::from(cut.discarded_frames > 0);
                    assert_eq!(cut, at_once.interrupt(), "{name}");
                }
                6 => assert_eq!(
                    playout.wait_idle(Instant::now()),
                    at_once.wait_idle(Instant::now()),
                    "{name}"
                ),
                _ => {
                    playout.pump();
                    at_once.pump();
                    let frames = 1 + random.below(rate as usize / 60);
                    let heard = bits(backend.system_read(mic.id(), frames));
                    let expected = bits(other_backend.system_read(other_mic.id(), frames));
                    assert!(heard == expected, "{name}: other audio");
                }
            }
            assert_eq!(playout.queued_frames(), at_once.queued_frames(), "{name}");
        }
        assert!(long > 10 && cuts > 3, "{input:?}: {long} long, {cuts} cut");
    }
}

/// Ten minutes queued but for `room` frames, all silence.
fn almost_full(playout: &Playout, room: usize) {
    let frames = 600 * 48_000 - room;
    assert_eq!(playout.push_piece(None, vec![0.0; frames].into()), frames);
}

#[test]
fn past_ten_minutes_a_long_push_is_cut_or_refused_as_one_converted_at_once() {
    // 44.1 kHz, so the resampler is seldom at the start of its filter.
    let input = format(44_100, 1, I16);
    let (backend, mic, playout) = setup_from(input, 48_000, 1);
    let (other_backend, other_mic, at_once) = setup_from(input, 48_000, 1);
    let mut random = Random(9);
    let both = |bytes: &[u8]| {
        let queued = playout.push_bytes(bytes);
        assert_eq!(queued, push_at_once(&at_once, None, bytes));
        assert_eq!(playout.queued_frames(), at_once.queued_frames());
        queued
    };
    // Play what's queued on both but the last ten minutes less `left` frames.
    let take = |frames: usize| {
        for playout in [&playout, &at_once] {
            let mut state = playout.shared.lock();
            let mut out = vec![0.0; frames];
            state.queue.take_to(&mut out);
            state.replies[0].queued -= frames;
        }
    };
    almost_full(&playout, 10_000);
    almost_full(&at_once, 10_000);

    let cut_short = both(&random.audio(input, 2 * 44_100 + 1));
    let refused = both(&random.audio(input, 2 * 30_000));
    let short_refused = both(&random.audio(input, 333));
    take(600 * 48_000 - 9_000); // into what was cut short
    let after = both(&random.audio(input, 2 * 20_000)); // goes on after the refused

    assert_eq!((cut_short, refused, short_refused), (10_000, 0, 0));
    assert!(after > 21_000);
    for _ in 0..80 {
        playout.pump();
        at_once.pump();
        let heard = bits(backend.system_read(mic.id(), 480));
        assert!(heard == bits(other_backend.system_read(other_mic.id(), 480)));
    }
    assert_eq!(playout.queued_frames(), 0);
}

#[test]
fn a_push_longer_than_ten_minutes_fills_the_queue_and_copies_no_more_than_that() {
    let slow = format(11_025, 1, MuLaw); // 110.25 frames in 10 ms: not a whole number
    let (_backend, _mic, playout) = setup_from(slow, 48_000, 1);
    let bytes = vec![0xFF; 11_025 * 700];

    let queued = playout.push_bytes(&bytes);
    let mut state = playout.shared.lock();
    let mut left = state.queue.len();
    let mut out = vec![1.0; 48_000];
    while left > 0 {
        let n = left.min(out.len());
        state.queue.take_to(&mut out[..n]);
        left -= n;
        assert_eq!(state.queue.len(), left);
    }
    drop(state);

    assert_eq!(queued, 600 * 48_000);
    let mut converter = Converter::new(slow, AudioFormat::DEVICE).unwrap();
    let whole = Piece::later(&bytes, 11_025 * 601, &mut converter);
    assert_eq!(whole.len(), 700 * 48_000, "it counts all of them");
    assert_eq!(whole.held(), 11_025 * 601);
}
