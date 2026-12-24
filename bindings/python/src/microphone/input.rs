//! What a microphone is written in, and turning it into the Device's samples.

use super::*;

/// How a microphone turns what write() is given into the Device's samples.
pub(super) enum Input {
    /// Already the Device's format (float at its rate and channels): read as it
    /// is. `tail` holds the bytes of a frame split across calls, as the
    /// Converter would.
    Device { tail: Vec<u8>, frame_bytes: usize },
    /// Any other format: through the SDK's Converter.
    Convert(sdk::Converter),
}

impl Input {
    pub(super) fn new(format: sdk::AudioFormat, device: sdk::AudioFormat) -> PyResult<Input> {
        Ok(if format == device {
            Input::Device {
                tail: Vec::new(),
                frame_bytes: 4 * usize::from(device.channels),
            }
        } else {
            Input::Convert(sdk::Converter::new(format, device).map_err(to_py)?)
        })
    }

    /// `bytes` as the Device's samples; a frame split across calls is kept back.
    fn samples(&mut self, bytes: &[u8]) -> Vec<f32> {
        match self {
            Input::Convert(converter) => {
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

impl Writing {
    pub(super) fn convert_input(
        &mut self,
        py: Python<'_>,
        data: &Bound<'_, PyAny>,
    ) -> PyResult<Vec<f32>> {
        let bytes = audio_bytes(data)?;
        Ok(if bytes.len() < LONG_BYTES {
            self.input.samples(&bytes)
        } else {
            py.detach(|| self.input.samples(&bytes))
        })
    }
}
