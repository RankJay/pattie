//! The Converter: one stream from one audio format to another.

use super::Resampler;
use super::codecs::encode_into;
use crate::Error;
use crate::audio::format::{AudioFormat, Encoding};
use std::fmt;

/// The sample rates a `AudioFormat` may have.
const RATES: [u32; 9] = [
    8_000, 11_025, 16_000, 22_050, 24_000, 32_000, 44_100, 48_000, 96_000,
];

impl AudioFormat {
    fn check(&self) -> Result<(), Error> {
        if RATES.contains(&self.rate) && (1..=8).contains(&self.channels) {
            Ok(())
        } else {
            Err(Error::UnsupportedFormat)
        }
    }

    /// Bytes one frame (one sample per channel) takes.
    pub(super) fn frame_bytes(&self) -> usize {
        self.sample_bytes() * usize::from(self.channels)
    }

    /// Bytes one sample takes.
    pub(super) fn sample_bytes(&self) -> usize {
        match self.encoding {
            Encoding::F32 => 4,
            Encoding::I16 => 2,
            Encoding::MuLaw => 1,
        }
    }
}

/// Converts a stream from one `AudioFormat` to another, keeping state across calls.
pub struct Converter {
    pub(super) from: AudioFormat,
    pub(super) to: AudioFormat,
    /// Bytes of a frame split across calls, waiting for the rest.
    pub(super) pending: Vec<u8>,
    /// One per channel resampled (after mixing down, before mixing up); none when
    /// the rates match.
    pub(super) resamplers: Vec<Resampler>,
    /// Working buffers kept from call to call, so a stream converted in small
    /// pieces allocates only while they grow: the decoded input (then mixed
    /// down), one channel of it, each channel resampled, and what `convert`
    /// encodes.
    pub(super) decoded: Vec<f32>,
    pub(super) channel: Vec<f32>,
    pub(super) resampled: Vec<Vec<f32>>,
    pub(super) converted: Vec<f32>,
}

impl fmt::Debug for Converter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Converter")
            .field("from", &self.from)
            .field("to", &self.to)
            .finish()
    }
}

impl Converter {
    /// A converter from `from` to `to`; `UnsupportedFormat` for a rate outside the
    /// list on [`AudioFormat::rate`], channels outside 1 to 8, or a channel mapping
    /// other than mono to many (copied), many to mono (averaged) or the same count
    /// (each channel kept).
    pub fn new(from: AudioFormat, to: AudioFormat) -> Result<Converter, Error> {
        from.check()?;
        to.check()?;
        if from.channels != to.channels && from.channels != 1 && to.channels != 1 {
            return Err(Error::UnsupportedFormat);
        }
        let mut resamplers = Vec::new();
        if from.rate != to.rate {
            let first = Resampler::new(from.rate, to.rate);
            let channels = from.channels.min(to.channels);
            resamplers.extend((1..channels).map(|_| first.another()));
            resamplers.push(first);
        }
        let resampled = vec![Vec::new(); resamplers.len()];
        Ok(Converter {
            from,
            to,
            pending: Vec::new(),
            resamplers,
            decoded: Vec::new(),
            channel: Vec::new(),
            resampled,
            converted: Vec::new(),
        })
    }

    /// Converts `input` (bytes in the `from` format; any length, even part of a
    /// sample, which is kept for the next call) and appends the result to
    /// `output` (bytes in the `to` format).
    pub fn convert(&mut self, input: &[u8], output: &mut Vec<u8>) {
        output.reserve(self.samples_for(input.len()) * self.to.sample_bytes());
        let mut converted = std::mem::take(&mut self.converted);
        for piece in self.pieces(input) {
            converted.clear();
            self.piece_into(piece, &mut converted);
            encode_into(self.to.encoding, &converted, output);
        }
        self.converted = converted;
    }

    /// As `convert`, but the result as samples (interleaved, as the `to` format's
    /// rate and channels have them) instead of encoded bytes: what the Playout and
    /// the LiveWriter queue, with no encoding to bytes and parsing back.
    pub(crate) fn samples(&mut self, input: &[u8]) -> Vec<f32> {
        let mut out = Vec::new();
        self.samples_into(input, &mut out);
        out
    }
}

impl Converter {
    /// Starts a new stream: drops a frame split across calls and the resamplers'
    /// history, as a new converter would. For a Playout's interrupt: the next
    /// reply's bytes must not land after half a sample of the cut one.
    pub(crate) fn reset(&mut self) {
        self.drop_split_frame();
        self.resamplers.iter_mut().for_each(Resampler::restart);
    }

    /// Drops a frame split across calls, whose rest won't come; the stream goes
    /// on with the next whole one.
    pub(crate) fn drop_split_frame(&mut self) {
        self.pending.clear();
    }
}
