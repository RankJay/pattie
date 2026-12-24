//! What one call costs around the copy: locks, clock reads, thread priority. At
//! the chunk sizes apps use (1, 10 and 20 ms), the system's side played by moving
//! its counter, so nothing waits.
use super::{report_calls, signal};
use crate::backend::FakeBackend;
use crate::os::clock::os_now_ns;
use crate::os::pro_audio::ProAudio;
use crate::{AudioFormat, Device, Encoding, Kind};
use std::hint::black_box;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

const CALLS: u32 = 2_000;
const FORMATS: [(u32, u16); 3] = [(48_000, 1), (48_000, 2), (96_000, 8)];

fn device(backend: &FakeBackend, kind: Kind, (rate, channels): (u32, u16)) -> Device {
    Device::builder()
        .name("Bench")
        .kind(kind)
        .format(rate, channels)
        .buffer_frames(8_192)
        .backend(backend.backend())
        .create()
        .unwrap()
}

/// The system takes everything a Microphone's Ring holds.
fn take_all(device: &Device) {
    let ring = &device.inner().ring;
    let written = ring.write_frames().load(Ordering::Acquire);
    ring.read_frames().store(written, Ordering::Release);
}

/// The system plays `frames` frames to a Speaker (whatever the Ring holds there).
fn play(device: &Device, frames: usize) {
    let ring = &device.inner().ring;
    let read = ring.read_frames().load(Ordering::Acquire);
    ring.write_frames()
        .store(read + frames as u64, Ordering::Release);
}

#[test]
#[ignore = "benchmark"]
fn writer_and_reader_calls() {
    let backend = FakeBackend::new().unwrap();
    let far = Instant::now() + Duration::from_secs(3_600);
    for format in FORMATS {
        let (rate, channels) = format;
        for ms in [1usize, 10, 20] {
            let frames = rate as usize / 1_000 * ms;
            let mut samples = signal(frames * usize::from(channels));
            let what = format!("{rate} Hz {channels} ch {ms} ms");

            let mic = device(&backend, Kind::Microphone, format);
            let mut tx = mic.writer().unwrap();
            report_calls(&format!("write           {what}"), CALLS, || {
                for _ in 0..CALLS {
                    take_all(&mic);
                    black_box(tx.write(black_box(&samples)).unwrap());
                }
            });
            report_calls(&format!("write_paced     {what}"), CALLS, || {
                for _ in 0..CALLS {
                    take_all(&mic);
                    black_box(tx.write_paced(black_box(&samples), far).unwrap());
                }
            });
            drop((tx, mic));

            let speaker = device(&backend, Kind::Speaker, format);
            let mut rx = speaker.reader().unwrap();
            backend.system_write(speaker.id(), &samples); // starts its clock
            report_calls(&format!("read            {what}"), CALLS, || {
                for _ in 0..CALLS {
                    play(&speaker, frames);
                    black_box(rx.read(black_box(&mut samples)).unwrap());
                }
            });
            report_calls(&format!("read_timed      {what}"), CALLS, || {
                for _ in 0..CALLS {
                    play(&speaker, frames);
                    black_box(rx.read_timed(black_box(&mut samples), far).unwrap());
                }
            });
        }
    }
}

#[test]
#[ignore = "benchmark"]
fn device_queries() {
    let backend = FakeBackend::new().unwrap();
    let mic = device(&backend, Kind::Microphone, FORMATS[0]);
    let tx = mic.writer().unwrap();
    backend.system_read(mic.id(), 480);
    each("Instant::now", Instant::now);
    each("os_now_ns", os_now_ns);
    each("stats", || mic.stats());
    each("clock", || mic.clock());
    each("next_play_time", || tx.next_play_time());
    each("played_ms", || tx.played_ms());
    take_all(&mic);
    let far = Instant::now() + Duration::from_secs(3_600);
    each("wait_for_playout, all taken", || tx.wait_for_playout(far));
    each("MMCSS register and revert", ProAudio::register);
}

fn each<T>(name: &str, mut call: impl FnMut() -> T) {
    report_calls(name, CALLS, || {
        for _ in 0..CALLS {
            black_box(call());
        }
    });
}

#[test]
#[ignore = "benchmark"]
fn playout_and_live_writer_calls() {
    let backend = FakeBackend::new().unwrap();
    let far = Instant::now() + Duration::from_secs(3_600);
    for format in FORMATS {
        let (rate, channels) = format;
        let what = format!("{rate} Hz {channels} ch 10 ms");
        let piece = signal(rate as usize / 100 * usize::from(channels));
        let mic = device(&backend, Kind::Microphone, format);
        let playout = crate::Playout::manual(mic.inner().clone(), mic.format()).unwrap();
        report_calls(&format!("Playout::push and pump   {what}"), CALLS, || {
            for _ in 0..CALLS {
                black_box(playout.push(black_box(&piece)));
                take_all(&mic);
                playout.pump();
            }
        });
        report_calls(&format!("Playout::wait_idle, idle {what}"), CALLS, || {
            for _ in 0..CALLS {
                take_all(&mic);
                black_box(playout.wait_idle(far));
            }
        });
        drop((playout, mic));

        let mic = device(&backend, Kind::Microphone, format);
        let input = AudioFormat {
            rate: 24_000,
            channels: 1,
            encoding: Encoding::I16,
        };
        let live = crate::LiveWriter::manual(mic.inner().clone(), input).unwrap();
        report_calls(&format!("LiveWriter::push         {what}"), CALLS, || {
            for _ in 0..CALLS {
                black_box(live.push(black_box(&piece)));
            }
        });
        let bytes = vec![7u8; 480]; // 10 ms of 24 kHz mono PCM16
        report_calls(&format!("LiveWriter::push_bytes   {what}"), CALLS, || {
            for _ in 0..CALLS {
                black_box(live.push_bytes(black_box(&bytes)));
            }
        });
    }
}
