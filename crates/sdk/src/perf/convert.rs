//! The Converter and the drift resampler, and their output fingerprints.
use super::{report, signal};
use crate::audio::drift::resampler::AdaptiveResampler;
use crate::{AudioFormat, Converter, Encoding};
use std::collections::VecDeque;
use std::hint::black_box;

#[test]
#[ignore = "benchmark"]
fn converter() {
    // What AI stacks send, in 20 ms deltas, to a Device's float format; and a
    // Speaker's audio back to speech-to-text's.
    let cases = [
        (
            "pcm16 24k mono -> f32 48k mono",
            24_000,
            1,
            Encoding::I16,
            48_000,
            1,
            Encoding::F32,
        ),
        (
            "mulaw 8k mono  -> f32 48k mono",
            8_000,
            1,
            Encoding::MuLaw,
            48_000,
            1,
            Encoding::F32,
        ),
        (
            "pcm16 48k 8ch  -> f32 48k 8ch",
            48_000,
            8,
            Encoding::I16,
            48_000,
            8,
            Encoding::F32,
        ),
        (
            "f32 48k stereo -> pcm16 16k mono",
            48_000,
            2,
            Encoding::F32,
            16_000,
            1,
            Encoding::I16,
        ),
        (
            "pcm16 24k mono -> f32 96k 8ch",
            24_000,
            1,
            Encoding::I16,
            96_000,
            8,
            Encoding::F32,
        ),
        (
            "f32 44.1k 2ch  -> f32 48k 2ch",
            44_100,
            2,
            Encoding::F32,
            48_000,
            2,
            Encoding::F32,
        ),
    ];
    for (name, from_rate, from_ch, from_enc, to_rate, to_ch, to_enc) in cases {
        let from = AudioFormat {
            rate: from_rate,
            channels: from_ch,
            encoding: from_enc,
        };
        let to = AudioFormat {
            rate: to_rate,
            channels: to_ch,
            encoding: to_enc,
        };
        let seconds = 10u32;
        let mut input = Vec::new();
        Converter::new(
            AudioFormat {
                rate: from_rate,
                channels: from_ch,
                encoding: Encoding::F32,
            },
            from,
        )
        .unwrap()
        .convert(
            &signal((from_rate * seconds) as usize * usize::from(from_ch))
                .iter()
                .flat_map(|s| s.to_le_bytes())
                .collect::<Vec<u8>>(),
            &mut input,
        );
        let delta = input.len() / (seconds as usize * 50);
        let mut output = Vec::with_capacity(input.len() * 16);
        report(name, u64::from(from_rate * seconds), from_rate, || {
            let mut converter = Converter::new(from, to).unwrap();
            output.clear();
            for piece in input.chunks(delta) {
                converter.convert(black_box(piece), &mut output);
            }
            black_box(&output);
        });
        // The Playout's path: samples, not bytes.
        if to_enc == Encoding::F32 {
            report(
                &format!("{name} (samples)"),
                u64::from(from_rate * seconds),
                from_rate,
                || {
                    let mut converter = Converter::new(from, to).unwrap();
                    for piece in input.chunks(delta) {
                        black_box(converter.samples(black_box(piece)));
                    }
                },
            );
        }
    }
}

#[test]
#[ignore = "benchmark"]
fn adaptive_resampler() {
    // The LiveWriter's drift resampler: a 10 ms pass pulled at +37 ppm.
    for channels in [1usize, 2, 8] {
        let pass = 480usize;
        let passes = 1_000u64;
        let source = signal((pass + 8) * channels * passes as usize);
        report(
            &format!("adaptive resampler 48 kHz {channels} ch"),
            passes * pass as u64,
            48_000,
            || {
                let mut resampler = AdaptiveResampler::new(channels);
                resampler.set_ppm(37.0);
                let mut input: VecDeque<f32> = source.iter().copied().collect();
                for _ in 0..passes {
                    black_box(resampler.pull(&mut input, pass));
                }
            },
        );
    }
}
