//! The Ring's app side: a pass written or read.
use super::{report, signal};
use crate::ring::RingMemory;
use std::hint::black_box;
use std::sync::atomic::Ordering;

#[test]
#[ignore = "benchmark"]
fn ring_app_side() {
    // The app's side of a Ring: a 10 ms pass written (Microphone) or read
    // (Speaker), the system's side advanced by bumping its counter.
    for (rate, channels) in [(48_000u32, 1u16), (48_000, 2), (96_000, 8)] {
        let ring = RingMemory::with_format(8_192, rate, channels).unwrap();
        let pass = (rate / 100) as usize;
        let samples = signal(pass * usize::from(channels));
        let passes = 2_000u64;
        report(
            &format!("ring write  {rate} Hz {channels} ch"),
            passes * pass as u64,
            rate,
            || {
                for _ in 0..passes {
                    black_box(ring.write(black_box(&samples)));
                    let written = ring.write_frames().load(Ordering::Acquire);
                    ring.read_frames().store(written, Ordering::Release);
                }
            },
        );
        let mut out = vec![0.0f32; samples.len()];
        report(
            &format!("ring read   {rate} Hz {channels} ch"),
            passes * pass as u64,
            rate,
            || {
                for _ in 0..passes {
                    let read = ring.read_frames().load(Ordering::Acquire);
                    ring.write_frames()
                        .store(read + pass as u64, Ordering::Release);
                    black_box(ring.read(black_box(&mut out)));
                }
            },
        );
    }
}
