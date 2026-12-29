//! What a microphone is written in, and turning it into the Device's samples.

use super::*;

/// How a microphone turns what `write` is given into the Device's samples.
pub(super) enum Input {
    /// Already the Device's format (float at its rate and channels): read as it
    /// is. `tail` holds the bytes of a frame split across calls, as the
    /// Converter would.
    Device { tail: Vec<u8>, frame_bytes: usize },
    /// Any other format: through the SDK's Converter.
    Convert(sdk::Converter),
}

impl Input {
    pub(super) fn new(format: sdk::AudioFormat, device: sdk::AudioFormat) -> Result<Input> {
        Ok(if format == device {
            Input::Device {
                tail: Vec::new(),
                frame_bytes: frame_bytes(device),
            }
        } else {
            Input::Convert(sdk::Converter::new(format, device).map_err(to_js)?)
        })
    }

    /// The Device's samples for `bytes`: whole frames only, the rest kept.
    pub(super) fn samples(&mut self, bytes: &[u8]) -> Vec<f32> {
        match self {
            Input::Convert(converter) => {
                let mut converted = Vec::new();
                converter.convert(bytes, &mut converted);
                f32_samples(&converted)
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
