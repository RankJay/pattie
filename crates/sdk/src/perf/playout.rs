//! A Playout end to end: pushes, feeder passes, the system taking them.
use super::{report, signal};
use crate::backend::FakeBackend;
use crate::{Device, Playout};
use std::hint::black_box;
use std::sync::atomic::Ordering;
use std::time::Instant;

#[test]
#[ignore = "benchmark"]
fn playout_end_to_end() {
    // A reply pushed in 100 ms pieces, fed into the Ring pass by pass and taken
    // by the In-process core (the C core's read), as a Microphone streams.
    for (rate, channels) in [(48_000u32, 1u16), (96_000, 8)] {
        let backend = FakeBackend::new().unwrap();
        let lead = backend.backend().lead_frames() as usize;
        let mic = Device::builder()
            .name("Bench Mic")
            .format(rate, channels)
            .backend(backend.backend())
            .create()
            .unwrap();
        let format = mic.format();
        let playout = Playout::manual(mic.inner().clone(), format).unwrap();
        let seconds = 20u32;
        let piece = signal((rate / 10) as usize * usize::from(channels));
        let pass = (rate / 100) as usize;
        report(
            &format!("playout push+feed+take {rate} Hz {channels} ch"),
            u64::from(rate * seconds),
            rate,
            || {
                for _ in 0..seconds * 10 {
                    playout.push(&piece);
                }
                let mut left = (rate * seconds) as usize;
                while left > 0 {
                    playout.pump();
                    black_box(backend.system_read(mic.id(), pass.min(lead)));
                    left = left.saturating_sub(pass.min(lead));
                }
                playout.interrupt();
            },
        );
    }
}

#[test]
#[ignore = "benchmark"]
fn playout_breakdown() {
    // Where an 8-channel 96 kHz stream's time goes: pushes alone; feeding and
    // taking alone; and streaming (push 100 ms, feed its 10 passes, repeat).
    let (rate, channels) = (96_000u32, 8u16);
    let backend = FakeBackend::new().unwrap();
    let lead = backend.backend().lead_frames() as usize;
    let mic = Device::builder()
        .name("Bench Mic")
        .format(rate, channels)
        .backend(backend.backend())
        .create()
        .unwrap();
    let playout = Playout::manual(mic.inner().clone(), mic.format()).unwrap();
    let seconds = 20u32;
    let piece = signal((rate / 10) as usize * usize::from(channels));
    let pass = ((rate / 100) as usize).min(lead);
    let frames = u64::from(rate * seconds);
    report(
        "breakdown: push only (20 s in 100 ms pieces)",
        frames,
        rate,
        || {
            for _ in 0..seconds * 10 {
                playout.push(&piece);
            }
            playout.interrupt();
        },
    );
    let mut out = vec![0.0f32; pass * usize::from(channels)];
    report(
        "breakdown: take only (system_read per pass)",
        frames,
        rate,
        || {
            for _ in 0..(rate * seconds) as usize / pass {
                black_box(backend.system_read(mic.id(), pass));
            }
        },
    );
    report(
        "breakdown: ring write only (per pass)",
        frames,
        rate,
        || {
            for _ in 0..(rate * seconds) as usize / pass {
                mic.inner().ring.write(&out);
                let written = mic.inner().ring.write_frames().load(Ordering::Acquire);
                mic.inner()
                    .ring
                    .read_frames()
                    .store(written, Ordering::Release);
            }
        },
    );
    out.fill(0.0);
    report(
        "streaming: push 100 ms, then 10 passes",
        frames,
        rate,
        || {
            for _ in 0..seconds * 10 {
                playout.push(&piece);
                for _ in 0..(rate / 10) as usize / pass {
                    playout.pump();
                    black_box(backend.system_read(mic.id(), pass));
                }
            }
            playout.interrupt();
        },
    );
}

#[test]
#[ignore = "benchmark"]
fn feeder_pass_jitter() {
    // The worst feeder passes, which decide Gaps: an 8-channel 96 kHz stream
    // pushed in 1 s pieces (as a TTS reply arrives), each pass timed alone.
    let (rate, channels) = (96_000u32, 8u16);
    let backend = FakeBackend::new().unwrap();
    let lead = backend.backend().lead_frames() as usize;
    let mic = Device::builder()
        .name("Bench Mic")
        .format(rate, channels)
        .backend(backend.backend())
        .create()
        .unwrap();
    let playout = Playout::manual(mic.inner().clone(), mic.format()).unwrap();
    let piece = signal(rate as usize * usize::from(channels));
    let pass = ((rate / 100) as usize).min(lead);
    let mut times = Vec::new();
    for _ in 0..60 {
        playout.push(&piece);
        for _ in 0..rate as usize / pass {
            let start = Instant::now();
            playout.pump();
            times.push(start.elapsed().as_nanos() as u64);
            black_box(backend.system_read(mic.id(), pass));
        }
    }
    times.sort_unstable();
    let at = |q: f64| times[((times.len() - 1) as f64 * q) as usize] as f64 / 1_000.0;
    println!(
        "feeder pass us: median {:.2}  p99 {:.2}  p99.9 {:.2}  max {:.2}",
        at(0.5),
        at(0.99),
        at(0.999),
        at(1.0)
    );
}
