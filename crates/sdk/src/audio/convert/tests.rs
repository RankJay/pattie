//! The samples path (what the Playout and LiveWriter queue) against the bytes
//! path (`convert`, tested on its own in `tests/convert/`): the same audio.

use super::Converter;
use crate::audio::format::{AudioFormat, Encoding};

fn format(rate: u32, channels: u16, encoding: Encoding) -> AudioFormat {
    AudioFormat {
        rate,
        channels,
        encoding,
    }
}

/// A quarter of a second of a tone in `from`, as bytes.
#[expect(clippy::cast_precision_loss, reason = "test signal arithmetic")]
fn signal(from: AudioFormat) -> Vec<u8> {
    let samples = from.rate as usize / 4 * usize::from(from.channels);
    let mut floats = Converter::new(format(from.rate, from.channels, Encoding::F32), from)
        .expect("a supported format");
    let raw: Vec<u8> = (0..samples)
        .flat_map(|i| (0.4 * (i as f32 * 0.01).sin()).to_le_bytes())
        .collect();
    let mut bytes = Vec::new();
    floats.convert(&raw, &mut bytes);
    bytes
}

#[test]
fn samples_equal_the_converted_bytes_whatever_the_formats_and_the_pieces() {
    let device = |rate, channels| format(rate, channels, Encoding::F32);
    for (from, to) in [
        (device(48_000, 1), device(48_000, 1)), // the Device's own: no change
        (device(96_000, 8), device(96_000, 8)),
        (format(24_000, 1, Encoding::I16), device(48_000, 1)), // OpenAI Realtime
        (format(8_000, 1, Encoding::MuLaw), device(48_000, 2)), // telephony, up-mixed
        (format(44_100, 2, Encoding::I16), device(48_000, 1)), // down-mixed
        (device(96_000, 1), device(44_100, 1)),                // downsampled
    ] {
        let bytes = signal(from);
        let mut by_bytes = Converter::new(from, to).expect("supported");
        let mut by_samples = Converter::new(from, to).expect("supported");
        // Pieces that split samples and frames.
        for piece_len in [1, 7, 333, bytes.len()] {
            let (mut encoded, mut samples) = (Vec::new(), Vec::new());
            for piece in bytes.chunks(piece_len) {
                by_bytes.convert(piece, &mut encoded);
                samples.extend(by_samples.samples(piece));
            }
            let decoded: Vec<f32> = encoded
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| f32::from_le_bytes(*b))
                .collect();
            assert!(!samples.is_empty(), "{from:?} -> {to:?}");
            assert_eq!(
                samples.iter().map(|s| s.to_bits()).collect::<Vec<_>>(),
                decoded.iter().map(|s| s.to_bits()).collect::<Vec<_>>(),
                "{from:?} -> {to:?} in pieces of {piece_len}"
            );
        }
    }
}

#[test]
fn a_piece_that_completes_no_frame_of_several_channels_adds_nothing() {
    // Downsampling stereo a frame at a time: most pieces complete no output
    // frame, and each must add nothing rather than fail (a panic until
    // 2026-12-01, found by the e2e seeds); the whole still matches one call.
    let (from, to) = (
        format(48_000, 2, Encoding::F32),
        format(16_000, 2, Encoding::F32),
    );
    let bytes = signal(from);
    let mut whole = Vec::new();
    Converter::new(from, to)
        .expect("a supported format")
        .convert(&bytes, &mut whole);
    let mut converter = Converter::new(from, to).expect("a supported format");
    let mut pieces = Vec::new();
    for frame in bytes.chunks(8) {
        converter.convert(frame, &mut pieces);
    }
    assert_eq!(pieces, whole);
}

#[test]
fn a_reset_converter_is_as_good_as_new() {
    // Mid-frame and mid-filter: none of the first stream shows in the second.
    let (from, to) = (
        format(44_100, 2, Encoding::I16),
        format(48_000, 2, Encoding::F32),
    );
    let bytes = signal(from);
    let mut used = Converter::new(from, to).expect("a supported format");
    used.samples(&bytes[..1_003]);
    used.reset();
    let mut new = Converter::new(from, to).expect("a supported format");

    assert_eq!(used.samples(&bytes), new.samples(&bytes));
}

#[test]
fn a_working_buffer_past_a_second_of_the_largest_format_isnt_kept() {
    const MOST: usize = 768_000; // 96 kHz, 8 channels
    let (from, to) = (
        format(96_000, 2, Encoding::MuLaw),
        format(48_000, 2, Encoding::F32),
    );
    let mut converter = Converter::new(from, to).expect("a supported format");
    // What the buffers hold after a 10 ms call, having grown to `capacity` before.
    let mut held_after = |capacity: usize| {
        converter.decoded = Vec::with_capacity(capacity);
        converter.channel = Vec::with_capacity(capacity);
        converter
            .resampled
            .fill_with(|| Vec::with_capacity(capacity));
        assert_eq!(converter.samples(&[0x80; 2 * 960]).len(), 2 * 480);
        [&converter.decoded, &converter.channel]
            .into_iter()
            .chain(&converter.resampled)
            .map(Vec::capacity)
            .collect::<Vec<_>>()
    };

    assert_eq!(held_after(MOST), [MOST; 4]);
    assert_eq!(held_after(MOST + 1), [0; 4]);
}

#[test]
fn advancing_past_input_counts_and_leaves_the_stream_as_converting_it_does() {
    let bits = |samples: Vec<f32>| samples.into_iter().map(f32::to_bits).collect::<Vec<_>>();
    // Noise, so that one input too few or too many in the history shows.
    let mut seed = 1u32;
    let noise: Vec<u8> = std::iter::repeat_with(|| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        seed.to_le_bytes()[3]
    })
    .take(400_000)
    .collect();
    for (from_rate, to_rate) in super::converter::RATES
        .iter()
        .flat_map(|&a| super::converter::RATES.map(|b| (a, b)))
    {
        // As mono, as many channels, up-mixed and down-mixed.
        for (from_channels, to_channels) in [(1, 1), (3, 3), (1, 2), (2, 1)] {
            let from = format(from_rate, from_channels, Encoding::I16);
            let to = format(to_rate, to_channels, Encoding::F32);
            let mut converting = Converter::new(from, to).expect("supported");
            let mut advancing = converting.fork();
            let (taps, down) = converting.resamplers.first().map_or((1, 1), |resampler| {
                let down = usize::try_from(resampler.down).expect("small");
                (resampler.taps, down)
            });
            // Frames around what the history holds and around whole turns of the
            // filter, and some odd numbers; most with part of a frame as well.
            let frames = [taps - 1, taps, taps + 1, taps + down - 1, taps + down];
            let odd = [0, 1, 2 * down + taps + 1, 1_009, 4_999, 7 * down + 333];
            let mut at = 0;
            for (i, frames) in frames.into_iter().chain(odd).enumerate() {
                let len = frames * from.frame_bytes() + [0, 1, 3][i % 3] % from.frame_bytes();
                let (piece, rest) = noise[at..].split_at(len);
                at += len;
                let forked = advancing.fork().samples(piece);

                let made = converting.samples(piece);
                let counted = advancing.advance_past(piece);

                let name = format!("{from:?} -> {to:?}, {len} bytes");
                assert_eq!(counted, made.len(), "{name}");
                assert!(bits(forked) == bits(made), "{name}: a fork differs");
                let next = &rest[..(taps + 2 * down + 1) * from.frame_bytes()];
                let after = bits(converting.fork().samples(next));
                assert!(bits(advancing.fork().samples(next)) == after, "{name}");
            }
        }
    }
}
