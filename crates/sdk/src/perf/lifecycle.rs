//! What starting, stopping and cutting cost: a Device, its Playout or
//! LiveWriter, a Converter's filter, an interrupt.
use super::{report_calls, signal};
use crate::backend::FakeBackend;
use crate::{AudioFormat, Converter, Device, Encoding};
use std::hint::black_box;

const TIMES: u32 = 20;

fn mic(backend: &FakeBackend, (rate, channels): (u32, u16)) -> Device {
    Device::builder()
        .name("Bench Mic")
        .format(rate, channels)
        .backend(backend.backend())
        .create()
        .unwrap()
}

fn pcm16(rate: u32, channels: u16) -> AudioFormat {
    AudioFormat {
        rate,
        channels,
        encoding: Encoding::I16,
    }
}

#[test]
#[ignore = "benchmark"]
fn device_and_feeders() {
    let backend = FakeBackend::new().unwrap();
    for format in [(48_000, 1), (96_000, 8)] {
        let (rate, channels) = format;
        let what = format!("{rate} Hz {channels} ch");
        report_calls(&format!("create, drop a Device      {what}"), TIMES, || {
            for _ in 0..TIMES {
                black_box(mic(&backend, format));
            }
        });
        let mic = mic(&backend, format);
        report_calls(&format!("start, drop a Playout      {what}"), TIMES, || {
            for _ in 0..TIMES {
                black_box(mic.playout().unwrap());
            }
        });
        report_calls(&format!("start, drop a LiveWriter   {what}"), TIMES, || {
            for _ in 0..TIMES {
                black_box(mic.live_writer(mic.format()).unwrap());
            }
        });
    }
}

#[test]
#[ignore = "benchmark"]
fn converter_and_interrupt() {
    // From the formats AI stacks send (and the largest filter there is) to a
    // Device's.
    let backend = FakeBackend::new().unwrap();
    for (from, to) in [
        (pcm16(24_000, 1), (48_000, 1)),
        (pcm16(16_000, 1), (48_000, 1)),
        (pcm16(22_050, 1), (48_000, 1)),
        (pcm16(44_100, 2), (48_000, 2)),
        (pcm16(48_000, 8), (44_100, 8)),
        (pcm16(11_025, 1), (96_000, 1)),
    ] {
        let mic = mic(&backend, to);
        let what = format!("{}/{} -> {}/{}", from.rate, from.channels, to.0, to.1);
        report_calls(&format!("Converter::new        {what}"), TIMES, || {
            for _ in 0..TIMES {
                black_box(Converter::new(from, mic.format()).unwrap());
            }
        });
        let playout = crate::Playout::manual(mic.inner().clone(), from).unwrap();
        let bytes = vec![7u8; from.rate as usize / 50 * usize::from(from.channels) * 2];
        report_calls(&format!("push 20 ms, interrupt {what}"), TIMES, || {
            for _ in 0..TIMES {
                playout.push_bytes(&bytes);
                black_box(playout.interrupt());
            }
        });
    }
}

#[test]
#[ignore = "benchmark"]
fn interrupt_of_a_long_reply() {
    // A minute queued in 20 ms deltas, and one that has played for a minute.
    let backend = FakeBackend::new().unwrap();
    let mic = mic(&backend, (48_000, 1));
    let playout = crate::Playout::manual(mic.inner().clone(), mic.format()).unwrap();
    let piece = signal(960);
    let mut spent = [Vec::new(), Vec::new()];
    for _ in 0..TIMES {
        for (played, times) in spent.iter_mut().enumerate() {
            for _ in 0..3_000 {
                playout.push(&piece);
            }
            for _ in 0..played * 6_000 {
                playout.pump();
                backend.system_read(mic.id(), 480);
            }
            let start = std::time::Instant::now();
            black_box(playout.interrupt());
            times.push(start.elapsed().as_nanos() as f64 / 1_000.0);
        }
    }
    for (name, times) in ["queued", "played"].iter().zip(&mut spent) {
        times.sort_by(f64::total_cmp);
        println!(
            "interrupt, a minute {name}: median {:.1} us, worst {:.1}",
            times[times.len() / 2],
            times[times.len() - 1]
        );
    }
}
