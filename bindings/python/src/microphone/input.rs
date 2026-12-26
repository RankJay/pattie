//! What a microphone is written in, and turning it into the Device's samples.

use super::*;

/// How a microphone turns what write() is given into the Device's samples.
pub(super) enum Input {
    /// Already the Device's format (float at its rate and channels): read as it
    /// is. `tail` holds the bytes of a frame split across calls, as the
    /// Converter would.
    Device { tail: Vec<u8>, frame_bytes: usize },
    /// Any other format: through the SDK's Converter. `format` and `device` make
    /// a new one.
    Convert {
        converter: sdk::Converter,
        format: sdk::AudioFormat,
        device: sdk::AudioFormat,
    },
}

impl Input {
    pub(super) fn new(format: sdk::AudioFormat, device: sdk::AudioFormat) -> PyResult<Input> {
        Ok(if format == device {
            Input::Device {
                tail: Vec::new(),
                frame_bytes: 4 * usize::from(device.channels),
            }
        } else {
            Input::Convert {
                converter: sdk::Converter::new(format, device).map_err(to_py)?,
                format,
                device,
            }
        })
    }

    /// Forgets a frame split across calls and what resampling remembers: what's
    /// written next is heard as on a new microphone.
    fn start_clean(&mut self) -> PyResult<()> {
        match self {
            Input::Convert { format, device, .. } => *self = Input::new(*format, *device)?,
            Input::Device { tail, .. } => tail.clear(),
        }
        Ok(())
    }

    /// `bytes` as the Device's samples; a frame split across calls is kept back.
    fn samples(&mut self, bytes: &[u8]) -> Vec<f32> {
        match self {
            Input::Convert { converter, .. } => {
                let mut converted = Vec::new();
                converter.convert(bytes, &mut converted);
                f32_samples(&converted)
            }
            Input::Device { tail, frame_bytes }
                if tail.is_empty() && bytes.len().is_multiple_of(*frame_bytes) =>
            {
                f32_samples(bytes)
            }
            Input::Device { tail, frame_bytes } => {
                tail.extend_from_slice(bytes);
                let whole = tail.len() / *frame_bytes * *frame_bytes;
                let samples = f32_samples(&tail[..whole]);
                tail.drain(..whole);
                samples
            }
        }
    }
}

/// write()'s side of a microphone: held for a whole paced write, so it has its
/// own lock, apart from the Device that stats and close() need at any moment.
pub(super) struct Writing {
    /// Created by the first write, so a playout() can take the slot instead.
    pub(super) writer: Option<sdk::Writer>,
    pub(super) input: Input,
}

/// Audio from this size up is converted without the GIL: a minute of speech takes
/// tens of milliseconds, longer than another Device's audio may wait for its
/// thread. Smaller audio takes about one at most, less than getting the GIL back can.
const LONG_BYTES: usize = 32 * 1024;

impl Microphone {
    /// `data` as the Device's samples. In this order: audio that's refused doesn't
    /// take the writer, and a write refused the writer leaves nothing in the input.
    pub(super) fn samples(
        &self,
        py: Python<'_>,
        writing: &mut Writing,
        data: &Bound<'_, PyAny>,
    ) -> PyResult<Vec<f32>> {
        let bytes = audio_bytes(data)?;
        self.writer(py, writing)?;
        Ok(writing.convert(py, &bytes))
    }
}

impl Writing {
    fn convert(&mut self, py: Python<'_>, bytes: &[u8]) -> Vec<f32> {
        if bytes.len() < LONG_BYTES {
            self.input.samples(bytes)
        } else {
            py.detach(|| self.input.samples(bytes))
        }
    }

    /// Writes `samples` at the listeners' pace until `deadline` or `closing`, and
    /// returns how many frames went in. If that isn't all of them (the time ran out,
    /// Ctrl+C), what's written next is new audio, not the end of a frame cut here.
    pub(super) fn write_paced(
        &mut self,
        py: Python<'_>,
        samples: &[f32],
        channels: usize,
        deadline: Instant,
        closing: &AtomicBool,
    ) -> PyResult<usize> {
        // Whole frames only: the input keeps a frame split across calls.
        let frames = samples.len() / channels;
        let mut written = 0;
        let writer = self.writer.as_mut().expect("taken by `samples`");
        let stopped = loop {
            let rest = &samples[written * channels..];
            let piece = piece_end(deadline);
            match py.detach(|| writer.write_paced(rest, piece)) {
                Ok(more) => written += more,
                Err(error) => break Err(to_py(error)),
            }
            if written == frames || closing.load(Ordering::Acquire) || Instant::now() >= deadline {
                break Ok(());
            }
            if let Err(ctrl_c) = py.check_signals() {
                break Err(ctrl_c);
            }
        };
        if written < frames {
            self.input.start_clean()?;
        }
        stopped.map(|()| written)
    }
}
