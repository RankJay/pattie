//! A long `push_bytes`, which the feeder converts as the Ring takes it: nothing but
//! the time it takes may differ from converting it in the push.

#![expect(
    clippy::unwrap_used,
    reason = "test helpers: a failure should stop the test loudly"
)]

use super::interrupt::play;
use super::*;
use crate::Encoding::{F32, I16, MuLaw};

fn push(playout: &Playout, reply: Option<&str>, bytes: &[u8]) -> usize {
    match reply {
        Some(reply) => playout.push_reply_bytes(reply, bytes),
        None => playout.push_bytes(bytes),
    }
}

const fn format(rate: u32, channels: u16, encoding: crate::Encoding) -> AudioFormat {
    AudioFormat {
        rate,
        channels,
        encoding,
    }
}

const PCM_24K: AudioFormat = format(24_000, 1, I16);

/// Numbers that look random and are the same every run (xorshift).
struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 >> 33).unwrap() % limit
    }

    /// Audio in `format`: noise, at most half of full scale in floats.
    fn audio(&mut self, format: AudioFormat, len: usize) -> Vec<u8> {
        if format.encoding != F32 {
            return (0..len).map(|_| self.below(256).to_le_bytes()[0]).collect();
        }
        let samples = (0..len / 4 + 1).flat_map(|_| {
            let sample = f32::from(u16::try_from(self.below(65_536)).unwrap());
            (sample / 65_536.0 - 0.5).to_le_bytes()
        });
        samples.take(len).collect()
    }
}

fn bits(samples: Option<Vec<f32>>) -> Vec<u32> {
    samples.unwrap().into_iter().map(f32::to_bits).collect()
}

mod at_once;
mod threads;

#[test]
fn a_long_push_is_converted_as_the_ring_takes_it() {
    let (backend, mic, playout) = setup_from(PCM_24K, 48_000, 1);

    let queued = playout.push_bytes(&vec![7; 2 * 24_000 * 60]);
    let converted = || playout.shared.lock().queue.iter().count();
    let at_first = converted();
    let mut most = 0;
    for _ in 0..200 {
        playout.pump();
        backend.system_read(mic.id(), 480);
        most = most.max(converted());
    }

    assert_eq!(queued, 48_000 * 60);
    assert!(at_first <= 480 && most <= 480, "{at_first}, {most}");
}

#[test]
fn a_split_sample_is_dropped_where_the_key_changes_in_a_backlog() {
    let same_rate = format(48_000, 1, I16);
    let (backend, mic, playout) = setup_from(same_rate, 48_000, 1);
    let level = |high: u8, samples: usize| [0x00, high].repeat(samples);
    let mut first = level(0x40, 9_600); // 0.5, 200 ms of it
    first.push(0x7F); // and half a sample

    let queued = [
        playout.push_reply_bytes("a", &first),
        playout.push_reply_bytes("b", &level(0x20, 9_600)), // 0.25
        playout.push_reply_bytes("b", &level(0x10, 1)),     // short: 0.125
    ];
    playout.pump();
    let heard = play(&backend, &mic, &playout, 19_201);

    assert_eq!(queued, [9_600, 9_600, 1]);
    assert!(heard[..9_600].iter().all(|&s| s == 0.5));
    assert!(heard[9_600..19_200].iter().all(|&s| s == 0.25));
    assert_eq!(heard[19_200], 0.125);
}

#[test]
fn an_interrupt_in_a_long_push_starts_the_conversion_afresh() {
    let (backend, mic, playout) = setup_from(PCM_24K, 48_000, 1);
    let (fresh_backend, fresh_mic, fresh) = setup_from(PCM_24K, 48_000, 1);
    let mut random = Random(5);
    playout.push_bytes(&random.audio(PCM_24K, 48_001)); // ends in half a sample
    play(&backend, &mic, &playout, 4_800);

    playout.interrupt();
    play(&backend, &mic, &playout, 4_800); // the lead plays out
    for playout in [&playout, &fresh] {
        playout.pump();
    }
    play(&fresh_backend, &fresh_mic, &fresh, 4_800);
    let next = random.audio(PCM_24K, 24_000);
    assert_eq!(playout.push_bytes(&next), fresh.push_bytes(&next));

    let heard = play(&backend, &mic, &playout, 14_400);
    let expected = play(&fresh_backend, &fresh_mic, &fresh, 14_400);
    assert!(expected.iter().any(|&s| s != 0.0));
    assert!(heard == expected);
}

#[test]
fn waiting_until_idle_waits_for_what_is_still_to_be_converted() {
    let (backend, mic, playout) = setup_from(PCM_24K, 48_000, 1);
    playout.push_bytes(&[7; 2 * 6_000]); // 250 ms
    playout.pump();

    play(&backend, &mic, &playout, 11_999);
    let before_the_last_frame = playout.wait_idle(Instant::now());
    play(&backend, &mic, &playout, 1);
    let after_it = playout.wait_idle(Instant::now());

    assert_eq!((before_the_last_frame, after_it), (false, true));
    assert!(playout.shared.lock().queue.spent.is_empty());
}

/// The feeder must not allocate, and slices of an uneven rate don't all make as
/// many samples: the buffer has room for the longest from the start.
#[test]
fn a_long_push_never_grows_its_buffer() {
    for from in [8_000, 11_025, 22_050, 44_100, 48_000] {
        for to in [16_000, 44_100, 48_000, 96_000] {
            for channels in [1, 2, 8] {
                let mut converter =
                    Converter::new(format(from, channels, I16), format(to, channels, F32)).unwrap();
                let bytes = vec![1; converter.input_bytes(1_000)];
                // From the start of a stream, then partway between two inputs.
                for _ in 0..3 {
                    let mut piece = piece::Piece::later(&bytes, bytes.len(), &mut converter);
                    let room = piece.samples.capacity();
                    while piece.convert_next() {}
                    let case = format!("{from} -> {to}, x{channels}");
                    assert_eq!(piece.samples.capacity(), room, "{case}");
                    converter.samples(&vec![1; 2 * usize::from(channels) * 1_237]);
                }
            }
        }
    }
}
