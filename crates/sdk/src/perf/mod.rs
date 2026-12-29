//! Throughput benchmarks for the audio hot paths, ignored by default:
//! `cargo test -p pattie --release --lib perf:: -- --ignored --nocapture --test-threads 1`.
//! Each prints nanoseconds per frame (best of several runs) and how many times
//! faster than real time that is, so a change can be measured A/B on one machine.
#![allow(
    clippy::unwrap_used,
    clippy::print_stdout,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "benchmark arithmetic on small, known numbers"
)]

use std::time::Instant;

mod calls;
mod convert;
mod fingerprints;
mod lifecycle;
mod long_push;
mod playout;
mod ring;

const RUNS: usize = 7;

/// Runs `body` (which processes `frames` frames at `rate`) `RUNS` times and
/// prints the best: ns per frame and the real-time multiple.
pub(super) fn report(name: &str, frames: u64, rate: u32, mut body: impl FnMut()) {
    body(); // warm up: caches, allocations, branch predictors
    let best = (0..RUNS)
        .map(|_| {
            let start = Instant::now();
            body();
            start.elapsed().as_nanos()
        })
        .min()
        .unwrap();
    let per_frame = best as f64 / frames as f64;
    let realtime = 1e9 / f64::from(rate) / per_frame;
    println!("{name:<46} {per_frame:>9.2} ns/frame  {realtime:>12.0}x realtime");
}

/// As `report`, for `calls` calls of one SDK function: nanoseconds per call, the
/// median run and the best.
pub(super) fn report_calls(name: &str, calls: u32, mut body: impl FnMut()) {
    body();
    let mut runs: Vec<f64> = (0..RUNS)
        .map(|_| {
            let start = Instant::now();
            body();
            start.elapsed().as_nanos() as f64 / f64::from(calls)
        })
        .collect();
    runs.sort_by(f64::total_cmp);
    println!(
        "{name:<46} {:>11.1} ns/call  (best {:.1})",
        runs[RUNS / 2],
        runs[0]
    );
}

pub(super) fn signal(samples: usize) -> Vec<f32> {
    (0..samples)
        .map(|i| ((i as f32) * 0.013).sin() * 0.5)
        .collect()
}

/// A fingerprint of every output bit: an optimization must leave these alone.
pub(super) fn fingerprint(bits: impl Iterator<Item = u32>) -> u64 {
    bits.fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}
