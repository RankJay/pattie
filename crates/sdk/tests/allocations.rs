//! The audio paths allocate nothing once they have settled: an allocation can wait
//! on the heap's lock behind a slower thread, and the feeders run at MMCSS
//! priority. (`LiveWriter::push_bytes` makes one buffer, on the app's thread.)
//! Counted with a global allocator, so this suite is its own binary.

use pattie::backend::FakeBackend;
use pattie::{AudioFormat, Converter, Device, Encoding, Kind};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

struct Counting;

/// Allocations while `app` runs, and by any thread but this one (a feeder).
static APP: AtomicU64 = AtomicU64::new(0);
static FEEDER: AtomicU64 = AtomicU64::new(0);

/// Who allocates on this thread.
#[derive(Clone, Copy, PartialEq)]
enum Who {
    Feeder,
    App,
    /// The Fake backend's side, which returns a new buffer per pass.
    System,
}

thread_local! {
    static WHO: Cell<Who> = const { Cell::new(Who::Feeder) };
}

fn count() {
    match WHO.try_with(Cell::get) {
        Ok(Who::App) => APP.fetch_add(1, Ordering::Relaxed),
        Ok(Who::Feeder) => FEEDER.fetch_add(1, Ordering::Relaxed),
        _ => 0,
    };
}

// SAFETY: every call goes to the system's allocator unchanged; counting touches
// only atomics and a thread-local with no destructor, which never allocate.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count();
        // SAFETY: the caller's contract, passed on.
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: as above.
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        count();
        // SAFETY: as above.
        unsafe { System.realloc(ptr, layout, size) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

/// Runs `call` counted as the app's.
fn app<T>(call: impl FnOnce() -> T) -> T {
    WHO.set(Who::App);
    let result = call();
    WHO.set(Who::System);
    result
}

/// What `pass` allocates over 200 passes after 50 to settle, as (app, feeder).
fn steady(mut pass: impl FnMut()) -> (u64, u64) {
    WHO.set(Who::System);
    (0..50).for_each(|_| pass());
    let before = (APP.load(Ordering::Relaxed), FEEDER.load(Ordering::Relaxed));
    (0..200).for_each(|_| pass());
    (
        APP.load(Ordering::Relaxed) - before.0,
        FEEDER.load(Ordering::Relaxed) - before.1,
    )
}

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
