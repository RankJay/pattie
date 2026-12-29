//! The audio paths allocate nothing once they have settled: an allocation can wait
//! on the heap's lock behind a slower thread, and the feeders run at MMCSS
//! priority. (`LiveWriter::push_bytes` makes one buffer, on the app's thread.)
//! Counted with a global allocator, so this suite is its own binary.

mod counting;

use counting::{app, steady};
use pattie::backend::FakeBackend;
use pattie::{AudioFormat, Converter, Device, Encoding, Kind};
use std::time::{Duration, Instant};

/// Waits until the feeder has filled `mic`'s Ring to `frames` again.
fn refilled(mic: &Device, frames: u64) {
    let give_up = Instant::now() + Duration::from_secs(5);
    while mic.stats().buffered_frames < frames {
        assert!(Instant::now() < give_up, "the feeder stopped feeding");
        std::thread::yield_now();
    }
}

/// One test, as the counts are the process's.
#[test]
fn a_settled_stream_allocates_nothing() {
    let backend = FakeBackend::new().unwrap();
    let new = |name: &str, kind| {
        let builder = Device::builder().name(name).kind(kind);
        builder.backend(backend.backend()).create().unwrap()
    };
    let far = Instant::now() + Duration::from_secs(600);
    let (tone, mut out) = (vec![0.5f32; 480], vec![0.0f32; 480]);
    let pcm = AudioFormat {
        rate: 24_000,
        channels: 1,
        encoding: Encoding::I16,
    };
    let bytes = vec![7u8; 480]; // 10 ms of it

    let mic = new("Writer", Kind::Microphone);
    let mut tx = mic.writer().unwrap();
    let paced_write = steady(|| {
        app(|| tx.write_paced(&tone, far)).unwrap();
        backend.system_read(mic.id(), 480);
    });
    assert_eq!(paced_write, (0, 0), "write_paced");

    let speaker = new("Reader", Kind::Speaker);
    let mut rx = speaker.reader().unwrap();
    let timed_read = steady(|| {
        backend.system_write(speaker.id(), &tone);
        app(|| rx.read_timed(&mut out, far)).unwrap();
    });
    assert_eq!(timed_read, (0, 0), "read_timed");

    let mic = new("Playout", Kind::Microphone);
    let playout = mic.playout_from(pcm).unwrap();
    refilled(&mic, 480);
    let lead = mic.stats().buffered_frames;
    let pushed = steady(|| {
        app(|| playout.push_bytes(&bytes));
        backend.system_read(mic.id(), 480);
        refilled(&mic, lead);
    });
    assert_eq!(pushed, (0, 0), "Playout::push_bytes and its feeder");

    // Two pushes a pass: the first reuses one of the two pieces emptied since and
    // frees the other, so the second makes one. Nothing else is allocated, least
    // of all with the feeder's lock held.
    let bursts = steady(|| {
        app(|| playout.push_bytes(&bytes[..240]));
        app(|| playout.push_bytes(&bytes[..240]));
        backend.system_read(mic.id(), 480);
        refilled(&mic, lead);
    });
    assert_eq!(bursts, (200, 0), "two pieces a pass");

    // An agent that waits between pushes: the list of emptied pieces keeps its room.
    let waited = steady(|| {
        app(|| playout.push_bytes(&bytes));
        backend.system_read(mic.id(), 480);
        refilled(&mic, lead);
        app(|| playout.wait_idle(Instant::now()));
    });
    assert_eq!(waited.1, 0, "the feeder after a wait_idle");

    // An agent cut short: each new reply takes a new piece, and a record of where its
    // audio went in the Ring, which the feeder makes. The lists keep their room.
    let interrupted = steady(|| {
        app(|| playout.push_bytes(&bytes));
        backend.system_read(mic.id(), 480);
        refilled(&mic, lead);
        app(|| playout.interrupt());
    });
    assert_eq!(interrupted, (200, 200), "a push after an interrupt");

    // A long push, which the feeder converts as it plays: ten minutes at once, and
    // one in every pass. The app's thread made and frees all it needs.
    app(|| playout.push_bytes(&vec![7u8; 2 * 24_000 * 600]));
    let converting = steady(|| {
        backend.system_read(mic.id(), 480);
        refilled(&mic, lead);
    });
    assert_eq!(converting, (0, 0), "converting a long push");

    // From 11,025 Hz, where not every slice makes as many samples as the last.
    let mic = new("Slow", Kind::Microphone);
    let slow = AudioFormat {
        rate: 11_025,
        ..pcm
    };
    let playout = mic.playout_from(slow).unwrap();
    refilled(&mic, 480);
    let long = vec![7u8; 2 * 1_213 + 1]; // 110 ms and half a sample
    let feeder = steady(|| {
        app(|| playout.push_bytes(&long));
        for _ in 0..11 {
            backend.system_read(mic.id(), 480);
            refilled(&mic, lead);
        }
    });
    assert_eq!(feeder.1, 0, "the feeder, a long push after another");

    let mic = new("Live", Kind::Microphone);
    let live = mic.live_writer(pcm).unwrap();
    refilled(&mic, 480);
    let (_, live_feeder) = steady(|| {
        app(|| live.push_bytes(&bytes));
        backend.system_read(mic.id(), 480);
        refilled(&mic, lead);
    });
    assert_eq!(live_feeder, 0, "the LiveWriter's feeder");

    let mut converter = Converter::new(pcm, AudioFormat::DEVICE).unwrap();
    let mut converted = Vec::new();
    let convert = steady(|| {
        converted.clear();
        app(|| converter.convert(&bytes, &mut converted));
    });
    assert_eq!(convert, (0, 0), "Converter::convert");
}
