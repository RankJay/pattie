//! Fingerprints of every output bit of the Converter and the drift resampler:
//! an optimization must print the same ones as the code before it.
use super::{fingerprint, signal};
use crate::audio::drift::resampler::AdaptiveResampler;
use crate::{AudioFormat, Converter, Encoding};
use std::collections::VecDeque;

#[test]
#[ignore = "benchmark"]
fn fingerprints() {
    for channels in [1usize, 2, 8] {
        let source = signal(200_000 * channels);
        let mut input: VecDeque<f32> = source.iter().copied().collect();
        let mut resampler = AdaptiveResampler::new(channels);
        let mut out = Vec::new();
        for (i, n) in [1usize, 7, 480, 13, 2_049, 480, 333]
            .iter()
            .cycle()
            .take(300)
            .enumerate()
        {
            resampler.set_ppm([37.0, -700.0, 1_000.0, 0.0, -3.5][i % 5]);
            out.extend(resampler.pull(&mut input, *n));
        }
        println!(
            "adaptive {channels} ch: {} samples, {:016x}, left {}",
            out.len(),
            fingerprint(out.iter().map(|s| s.to_bits())),
            input.len()
        );
    }
    let encodings = [Encoding::F32, Encoding::I16, Encoding::MuLaw];
    for (from_rate, to_rate) in [
        (24_000u32, 48_000u32),
        (8_000, 48_000),
        (48_000, 16_000),
        (44_100, 48_000),
        (48_000, 48_000),
        (24_000, 96_000),
    ] {
        for (from_ch, to_ch) in [(1u16, 1u16), (2, 2), (1, 8), (2, 1), (8, 8)] {
            for &from_enc in &encodings {
                for &to_enc in &encodings {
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
                    let mut bytes = Vec::new();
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
                        &signal(9_001 * usize::from(from_ch))
                            .iter()
                            .map(|s| s * 2.2)
                            .flat_map(|s| s.to_le_bytes())
                            .collect::<Vec<u8>>(),
                        &mut bytes,
                    );
                    let mut converter = Converter::new(from, to).unwrap();
                    let mut out = Vec::new();
                    let mut samples = Vec::new();
                    let mut sampler = Converter::new(from, to).unwrap();
                    for piece in bytes.chunks(331) {
                        converter.convert(piece, &mut out);
                        samples.extend(sampler.samples(piece));
                    }
                    println!(
                        "convert {from_rate}/{from_ch}/{from_enc:?} -> {to_rate}/{to_ch}/{to_enc:?}: {} {:016x} {:016x}",
                        out.len(),
                        fingerprint(out.iter().map(|&b| u32::from(b))),
                        fingerprint(samples.iter().map(|s| s.to_bits()))
                    );
                }
            }
        }
    }
}
