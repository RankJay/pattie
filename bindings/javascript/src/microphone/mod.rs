//! `Microphone`: a virtual microphone; what the app writes, other apps record.
//!
//! Locks are always taken in this order, so no two calls wait on each other:
//! `writing`, then `device`, then `handed`. Only `writing` is held while waiting for listeners,
//! and only on the Device's own thread.

use super::*;
use std::sync::atomic::AtomicUsize;

mod input;
mod loss;

use input::Input;
use loss::LossWatch;

/// What a write did: frames written, and a lost-audio warning to emit, if any.
#[napi(object)]
pub struct Written {
    pub frames: u32,
    pub warning: Option<String>,
}

/// `write`'s side of a microphone: held through a paced write, so it has its
/// own lock, apart from the Device that the getters and `close()` need.
struct Writing {
    /// Created by the first write, so a `playout()` can take the slot instead.
    writer: Option<sdk::Writer>,
    input: Input,
    /// Whether the last write was aborted, which can come after it was done.
    last: Cancelled,
}

/// What the JavaScript object and its waits share.
struct Shared {
    channels: u16,
    rate: u32,
    /// What `write` takes, and a Playout's default.
    format: sdk::AudioFormat,
    watch: LossWatch,
    /// Set by `close()` first: a write in progress stops and says what it wrote.
    closing: AtomicBool,
    /// How many `Asked` there are.
    asked: AtomicUsize,
    writing: Mutex<Writing>,
    /// `None` once closed.
    device: Mutex<Option<sdk::Device>>,
    /// The Playout or LiveWriter this microphone handed out, if any: closing
    /// the microphone closes that too.
    handed: Mutex<Option<Handed>>,
}

/// What a microphone handed out in place of `write()`.
enum Handed {
    Playout(Arc<PlayoutSlot>),
    Live(LiveSlot),
}

/// A `write` or `waitForPlayout` as JavaScript sees it: from the call until its
/// Promise resolves, so also before the Device's thread gets to it and after it
/// is done there. Let go of in `settle`, on the JavaScript thread: else whether
/// a call right after it is `ALREADY_TAKEN` would depend on the threads' timing.
struct Asked {
    shared: Arc<Shared>,
    /// Whether the microphone was still open then. A call asked for before
    /// `close()` ends with nothing done even when `close()` comes before the
    /// Device's thread gets to it; one asked for after is `CLOSED`.
    open: bool,
}

impl Asked {
    fn now(shared: &Arc<Shared>) -> Asked {
        shared.asked.fetch_add(1, Ordering::Relaxed);
        Asked {
            shared: shared.clone(),
            open: !shared.closing.load(Ordering::Acquire),
        }
    }
}

impl Drop for Asked {
    fn drop(&mut self) {
        self.shared.asked.fetch_sub(1, Ordering::Release);
    }
}

impl Shared {
    /// `writing`, for a call that never waits (it's on the JavaScript thread): a
    /// write or a `waitForPlayout` in progress holds it until listeners have
    /// taken everything, for good when nobody records.
    fn writing_now(&self) -> Result<MutexGuard<'_, Writing>> {
        if self.closing.load(Ordering::Acquire) {
            return Err(closed());
        }
        if self.asked.load(Ordering::Acquire) > 0 {
            return Err(coded(
                "ALREADY_TAKEN",
                "a write() or waitForPlayout() in progress has this microphone's writer: \
                 await it first",
            ));
        }
        // Free: only those calls lock it on another thread.
        Ok(lock(&self.writing))
    }

    /// The writer, created on first use; `CLOSED` once the microphone is.
    fn writer<'w>(&self, slot: &'w mut Option<sdk::Writer>) -> Result<&'w mut sdk::Writer> {
        let device = lock(&self.device);
        let device = device.as_ref().ok_or_else(closed)?;
        if slot.is_none() {
            *slot = Some(device.writer().map_err(to_js)?);
        }
        Ok(slot.as_mut().expect("set just above"))
    }

    /// The Device's stats, or `CLOSED`.
    fn stats(&self) -> Result<sdk::Stats> {
        let device = lock(&self.device);
        Ok(device.as_ref().ok_or_else(closed)?.stats())
    }

    /// The writer and the input for the next write. The input starts anew, as after a
    /// Playout's interrupt, if the last write was aborted or `anew` says one was before
    /// it began: the rest of a frame that one ended in won't come.
    fn begin<'w>(
        &self,
        writing: &'w mut Writing,
        anew: bool,
        cancelled: Cancelled,
    ) -> Result<(&'w mut sdk::Writer, &'w mut Input)> {
        let writer = self.writer(&mut writing.writer)?;
        if std::mem::replace(&mut writing.last, cancelled).get() || anew {
            writing.input = Input::new(self.format, device_format(self.rate, self.channels))?;
        }
        Ok((writer, &mut writing.input))
    }

    /// A paced write of `bytes`, on the Device's thread, until done, closed or
    /// cancelled. `anew`: see `begin`; `asked_open`: see `Asked`.
    fn write(
        &self,
        bytes: &[u8],
        anew: bool,
        cancelled: &Cancelled,
        asked_open: bool,
    ) -> Result<Written> {
        let mut writing = lock(&self.writing);
        if asked_open && self.closing.load(Ordering::Acquire) {
            return Ok(Written {
                frames: 0,
                warning: None,
            });
        }
        let (writer, input) = self.begin(&mut writing, anew, cancelled.clone())?;
        let channels = usize::from(self.channels);
        let stopped = || self.closing.load(Ordering::Acquire) || cancelled.get();
        // Converted a piece at a time: all of a long recording at once would
        // keep listeners, and `close()` on the JavaScript thread, waiting for it.
        let mut pieces = bytes.chunks(piece_bytes(self.format));
        let mut samples = input.samples(pieces.next().unwrap_or_default());
        let before = self.stats()?;
        let mut written = 0;
        loop {
            let mut rest = samples.as_slice();
            while !rest.is_empty() && !stopped() {
                let frames = writer.write_paced(rest, piece_end()).map_err(to_js)?;
                rest = &rest[frames * channels..];
                written += frames;
            }
            if stopped() {
                break;
            }
            let Some(piece) = pieces.next() else { break };
            samples = input.samples(piece);
        }
        // Closed meanwhile: the write says what it managed, and close() reports
        // what's held.
        let warning = match self.stats() {
            Ok(after) => self.watch.check(before, after, "write()")?,
            Err(_) => None,
        };
        Ok(Written {
            frames: u32::try_from(written).unwrap_or(u32::MAX),
            warning,
        })
    }

    /// What fits now, without waiting; the rest is dropped as Overflow.
    /// `anew`: see `begin`.
    fn write_nowait(&self, bytes: &[u8], anew: bool) -> Result<Written> {
        let mut writing = self.writing_now()?;
        let (writer, input) = self.begin(&mut writing, anew, Cancelled::of(None))?;
        let samples = input.samples(bytes);
        let before = self.stats()?;
        let written = writer.write(&samples).map_err(to_js)?;
        let warning = self.watch.check(before, self.stats()?, "writeNowait()")?;
        Ok(Written {
            frames: u32::try_from(written).unwrap_or(u32::MAX),
            warning,
        })
    }

    /// Waits until listeners have taken everything written, on the Device's
    /// thread: false if the microphone was closed first.
    fn wait_for_playout(&self, cancelled: &Cancelled, asked_open: bool) -> Result<bool> {
        let mut writing = lock(&self.writing);
        if asked_open && self.closing.load(Ordering::Acquire) {
            return Ok(false);
        }
        let writer = self.writer(&mut writing.writer)?;
        loop {
            if writer.wait_for_playout(piece_end()) {
                return Ok(true);
            }
            if self.closing.load(Ordering::Acquire) || cancelled.get() {
                return Ok(false);
            }
        }
    }
}

#[napi]
pub struct Microphone {
    id: u32,
    shared: Arc<Shared>,
    waits: Arc<Waits>,
}

#[napi]
impl Microphone {
    #[napi(constructor)]
    pub fn new(
        name: String,
        rate: u32,
        channels: u16,
        format: Option<Format>,
        strict: bool,
        backend: Option<&Backend>,
    ) -> Result<Self> {
        let device_format = device_format(rate, channels);
        let format = chosen_format(format.as_ref(), device_format)?;
        let input = Input::new(format, device_format)?;
        let device = create(&name, sdk::Kind::Microphone, rate, channels, backend)?;
        Ok(Microphone {
            id: device.id(),
            shared: Arc::new(Shared {
                channels,
                rate,
                format,
                watch: LossWatch::new(strict),
                closing: AtomicBool::new(false),
                asked: AtomicUsize::new(0),
                writing: Mutex::new(Writing {
                    writer: None,
                    input,
                    last: Cancelled::of(None),
                }),
                device: Mutex::new(Some(device)),
                handed: Mutex::new(None),
            }),
            waits: Arc::default(),
        })
    }

    /// The driver's ID for this Device.
    #[napi(getter)]
    pub fn id(&self) -> u32 {
        self.id
    }

    /// Writes `data` (bytes in the microphone's format) at the pace listeners
    /// take it; resolves with how many frames went in. `anew`: a write before it
    /// was aborted before it began.
    #[napi(ts_return_type = "Promise<Written>")]
    pub fn write<'env>(
        &self,
        env: &'env Env,
        data: Uint8Array,
        anew: bool,
        cancel: Option<&Cancel>,
    ) -> Result<Object<'env>> {
        let bytes = data.to_vec();
        let cancelled = Cancelled::of(cancel);
        let asked = Asked::now(&self.shared);
        self.waits.promise(
            env,
            move || {
                let written = asked.shared.write(&bytes, anew, &cancelled, asked.open)?;
                Ok((written, asked))
            },
            |_, (written, _asked)| Ok(written),
        )
    }

    /// Writes what fits now without waiting; the rest is dropped as Overflow.
    #[napi]
    pub fn write_nowait(&self, data: &[u8], anew: bool) -> Result<Written> {
        self.shared.write_nowait(data, anew)
    }

    /// Resolves with true once listeners have taken everything written so far,
    /// false if the microphone was closed first.
    #[napi(ts_return_type = "Promise<boolean>")]
    pub fn wait_for_playout<'env>(
        &self,
        env: &'env Env,
        cancel: Option<&Cancel>,
    ) -> Result<Object<'env>> {
        let cancelled = Cancelled::of(cancel);
        let asked = Asked::now(&self.shared);
        self.waits.promise(
            env,
            move || {
                let done = asked.shared.wait_for_playout(&cancelled, asked.open)?;
                Ok((done, asked))
            },
            |_, (done, _asked)| Ok(done),
        )
    }

    /// Never waits for a write in progress, so a meter can read it at any time.
    #[napi(getter)]
    pub fn stats(&self) -> Result<Stats> {
        Ok(self.shared.stats()?.into())
    }

    /// The microphone as a voice agent's output: push audio as fast as a model
    /// sends it, interrupt it the moment someone talks over it (ADR 0020). It
    /// takes the microphone's one writer; closing the microphone closes it too.
    #[napi]
    pub fn playout(&self, format: Option<Format>) -> Result<Playout> {
        let format = match format {
            Some(format) => format.sdk()?,
            None => self.shared.format,
        };
        let writing = self.shared.writing_now()?;
        let device = lock(&self.shared.device);
        let device = device.as_ref().ok_or_else(closed)?;
        if writing.writer.is_some() {
            return Err(to_js(sdk::Error::AlreadyTaken));
        }
        let playout = device.playout_from(format).map_err(to_js)?;
        let slot = Arc::new(PlayoutSlot::new(playout));
        *lock(&self.shared.handed) = Some(Handed::Playout(slot.clone()));
        Ok(Playout::new(slot, self.waits.clone()))
    }

    /// The microphone as the input of a live source: audio relayed in real time
    /// from something with its own clock, held at about 40 ms and kept there by
    /// resampling a few ppm (ADR 0022). It takes the microphone's one writer;
    /// closing the microphone closes it too.
    #[napi]
    pub fn live_writer(&self, format: Option<Format>) -> Result<LiveWriter> {
        let format = match format {
            Some(format) => format.sdk()?,
            None => self.shared.format,
        };
        let writing = self.shared.writing_now()?;
        let device = lock(&self.shared.device);
        let device = device.as_ref().ok_or_else(closed)?;
        if writing.writer.is_some() {
            return Err(to_js(sdk::Error::AlreadyTaken));
        }
        let live = device.live_writer(format).map_err(to_js)?;
        let slot: LiveSlot = Arc::new(Mutex::new(Some(Arc::new(live))));
        *lock(&self.shared.handed) = Some(Handed::Live(slot.clone()));
        Ok(LiveWriter::new(slot))
    }

    /// Where listeners had got to at the system's latest pass; null before it
    /// first ran. Never waits for a write in progress.
    #[napi(getter)]
    pub fn clock(&self) -> Result<Option<ClockAge>> {
        let device = lock(&self.shared.device);
        Ok(ClockAge::of(device.as_ref().ok_or_else(closed)?.clock()))
    }

    /// The age of the moment the next frame written will be taken (negative:
    /// it's to come); null before the system first ran.
    #[napi(getter)]
    pub fn next_play_age_ms(&self) -> Result<Option<f64>> {
        let device = lock(&self.shared.device);
        Ok(device
            .as_ref()
            .ok_or_else(closed)?
            .next_play_time()
            .map(age_ms))
    }

    /// Whether `close()` was called.
    #[napi(getter)]
    pub fn closed(&self) -> bool {
        lock(&self.shared.device).is_none()
    }

    /// Frames listeners have taken so far. Never waits for a write in progress:
    /// it's the count in the Device's clock (the same read counter).
    #[napi(getter)]
    pub fn played_frames(&self) -> Result<f64> {
        let device = lock(&self.shared.device);
        let device = device.as_ref().ok_or_else(closed)?;
        Ok(frames(device.clock().map_or(0, |clock| clock.frames)))
    }

    /// `playedFrames` in whole milliseconds.
    #[napi(getter)]
    pub fn played_ms(&self) -> Result<f64> {
        let played = self.played_frames()?;
        Ok((played * 1_000.0 / f64::from(self.shared.rate)).floor())
    }

    /// Removes the microphone. A write or wait in progress stops at once and
    /// resolves with what it managed. Closing twice is fine. Returns the warning
    /// for lost audio not yet reported, if any.
    #[napi]
    pub fn close(&self) -> Option<String> {
        self.shared.closing.store(true, Ordering::Release);
        if let Some(device) = lock(&self.shared.device).as_ref() {
            device.stop_waits();
        }
        self.waits.end();
        let mut writing = lock(&self.shared.writing);
        let mut device = lock(&self.shared.device);
        match lock(&self.shared.handed).take() {
            Some(Handed::Playout(slot)) => slot.close(),
            Some(Handed::Live(slot)) => drop(lock(&slot).take()),
            None => {}
        }
        // The writer and the playout share the Device; it goes once all do.
        writing.writer = None;
        device.take();
        self.shared.watch.flush()
    }
}

/// Garbage collected, or its Worker or Electron renderer gone, without
/// `close()`: the Device goes too, and other apps stop listing it.
impl Drop for Microphone {
    fn drop(&mut self) {
        self.close();
    }
}
