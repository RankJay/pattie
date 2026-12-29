//! `Playout::push_bytes` of short and long audio: the caller's time, and the
//! feeder's, which converts a long push as it plays.
use crate::backend::FakeBackend;
use crate::{AudioFormat, Device, Encoding, Playout};
use std::hint::black_box;
use std::time::{Duration, Instant};

const PCM_24K: AudioFormat = AudioFormat {
    rate: 24_000,
    channels: 1,
    encoding: Encoding::I16,
};

/// What the caller pushes, and the Device's rate: the usual case, and the
/// most work a pass can have.
const CASES: [(AudioFormat, u32); 3] = [
    (PCM_24K, 48_000),
    (
        AudioFormat {
            rate: 48_000,
            channels: 1,
            encoding: Encoding::F32,
        },
        48_000,
    ),
    (
        AudioFormat {
            rate: 44_100,
            channels: 8,
            encoding: Encoding::I16,
        },
        96_000,
    ),
];

fn microphone(backend: &FakeBackend, name: &str, from: AudioFormat, rate: u32) -> Device {
    let builder = Device::builder().name(name).format(rate, from.channels);
    builder.backend(backend.backend()).create().unwrap()
}

/// `ms` of sound in `from`.
fn audio(from: AudioFormat, ms: usize) -> Vec<u8> {
    let samples = from.rate as usize * ms / 1_000 * usize::from(from.channels);
    let level = |i: usize| (i % 1_000) as i16 * 9;
    match from.encoding {
        Encoding::F32 => (0..samples)
            .flat_map(|i| (f32::from(level(i)) / 32_768.0).to_le_bytes())
            .collect(),
        _ => (0..samples).flat_map(|i| level(i).to_le_bytes()).collect(),
    }
}

fn print_times(name: &str, mut times: Vec<u64>) {
    times.sort_unstable();
    let at = |q: f64| times[((times.len() - 1) as f64 * q) as usize] as f64 / 1_000.0;
    println!(
        "{name:<40} us: best {:.1}  median {:.1}  p99 {:.1}  p99.9 {:.1}  max {:.1}",
        at(0.0),
        at(0.5),
        at(0.99),
        at(0.999),
        at(1.0)
    );
}

#[test]
#[ignore = "benchmark"]
fn push_bytes_by_length() {
    for (from, rate) in CASES {
        for ms in [10, 20, 100, 200, 1_000, 10_000, 60_000, 600_000] {
            if from.channels == 8 && ms > 60_000 {
                continue; // 1.8 GB converted
            }
            let backend = FakeBackend::new().unwrap();
            let mic = microphone(&backend, "Bench Mic", from, rate);
            let playout = Playout::manual(mic.inner().clone(), from).unwrap();
            let bytes = audio(from, ms);
            let pushes = (2_000 / ms).clamp(7, 200);
            let timed = |call: &dyn Fn()| {
                let start = Instant::now();
                call();
                start.elapsed().as_nanos() as u64
            };
            let (pushed, cut): (Vec<u64>, Vec<u64>) = (0..pushes)
                .map(|_| {
                    let pushed = timed(&|| {
                        black_box(playout.push_bytes(&bytes));
                    });
                    playout.pump();
                    let cut = timed(&|| {
                        black_box(playout.interrupt());
                    });
                    (pushed, cut)
                })
                .unzip();
            let name = format!("{ms} ms of {}/{}", from.rate, from.channels);
            print_times(&format!("push {name}"), pushed);
            print_times(&format!("  interrupt {name}"), cut);
        }
    }
}

#[test]
#[ignore = "benchmark"]
fn feeder_pass_of_a_long_push() {
    for (from, rate) in CASES {
        let backend = FakeBackend::new().unwrap();
        let mic = microphone(&backend, "Bench Mic", from, rate);
        let playout = Playout::manual(mic.inner().clone(), from).unwrap();
        let bytes = audio(from, 30_000);
        let mut times = Vec::new();
        for _ in 0..4 {
            playout.push_bytes(&bytes);
            for _ in 0..2_990 {
                let start = Instant::now();
                playout.pump();
                times.push(start.elapsed().as_nanos() as u64);
                black_box(backend.system_read(mic.id(), rate as usize / 100));
            }
            playout.interrupt();
        }
        print_times(
            &format!("pass, {}/{} to {rate}", from.rate, from.channels),
            times,
        );
    }
}

#[test]
#[ignore = "benchmark"]
fn gaps_of_32_long_pushes() {
    // Real feeders, and a system that takes 10 ms from every Device each 10 ms.
    for (from, rate) in CASES {
        let backend = FakeBackend::new().unwrap();
        let agents: Vec<(Device, Playout)> = (0..32)
            .map(|i| {
                let mic = microphone(&backend, &format!("Bench Mic {i}"), from, rate);
                let playout = mic.playout_from(from).unwrap();
                (mic, playout)
            })
            .collect();
        let bytes = audio(from, 6_000);
        let start = Instant::now();
        for (_, playout) in &agents {
            playout.push_bytes(&bytes);
        }
        let pushing = start.elapsed();
        let gaps = || -> u64 { agents.iter().map(|(mic, _)| mic.stats().gap_frames).sum() };
        // The feeders' first passes, on their way to the lead, count on their own.
        let filled = |(mic, _): &(Device, Playout)| mic.stats().buffered_frames > 0;
        while !agents.iter().all(filled) {
            std::thread::yield_now();
        }
        let started = start.elapsed();
        let before = gaps();
        let start = Instant::now();
        for pass in 0..500 {
            while start.elapsed() < Duration::from_millis(10 * pass) {
                std::thread::yield_now();
            }
            for (mic, _) in &agents {
                black_box(backend.system_read(mic.id(), rate as usize / 100));
            }
        }
        println!(
            "32 of {}/{} to {rate}: pushed in {:.1} ms, all fed after {:.1} ms, gap {} frames in 5 s",
            from.rate,
            from.channels,
            pushing.as_secs_f64() * 1_000.0,
            started.as_secs_f64() * 1_000.0,
            gaps() - before
        );
    }
}
