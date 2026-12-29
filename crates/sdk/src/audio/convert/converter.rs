//! The Converter: one stream from one audio format to another.

use super::Resampler;
use super::codecs::encode_into;
use crate::Error;
use crate::audio::format::{AudioFormat, Encoding};
use std::fmt;

/// The sample rates a `AudioFormat` may have.
pub(super) const RATES: [u32; 9] = [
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
    /// A second converter at the same point of the same stream, with working
    /// buffers of its own.
    pub(crate) fn fork(&self) -> Converter {
        // Room for the longest split frame, so that keeping one never allocates.
        let mut pending = Vec::with_capacity(self.from.frame_bytes());
        pending.extend_from_slice(&self.pending);
        Converter {
            from: self.from,
            to: self.to,
            pending,
            resamplers: self.resamplers.clone(),
            decoded: Vec::new(),
            channel: Vec::new(),
            resampled: vec![Vec::new(); self.resampled.len()],
            converted: Vec::new(),
        }
    }

    /// Moves on as if it had converted `input`, and returns how many samples that
    /// would have made, in a time that doesn't grow with `input`.
    ///
    /// `down` input frames always make `up` output frames and leave the resampler
    /// at the same point between two inputs, so any number of those can be left
    /// out. Only the end of `input` is converted: enough to replace the
    /// resampler's whole history, and a frame split before `input` with it.
    pub(crate) fn advance_past(&mut self, input: &[u8]) -> usize {
        let (up, down, taps) = self.resamplers.first().map_or((1, 1, 1), |resampler| {
            let whole = |ratio| usize::try_from(ratio).unwrap_or(1);
            (whole(resampler.up), whole(resampler.down), resampler.taps)
        });
        let frame_bytes = self.from.frame_bytes();
        let turns = (input.len() / frame_bytes).saturating_sub(taps) / down;
        let end = self.samples(&input[turns * down * frame_bytes..]);
        turns * up * usize::from(self.to.channels) + end.len()
    }

    /// The input already is what `samples` makes of it: converting is only copying.
    pub(crate) fn only_copies(&self) -> bool {
        self.from.encoding == Encoding::F32
            && self.resamplers.is_empty()
            && self.from.channels == self.to.channels
    }

    /// Bytes of `ms` milliseconds of input, in whole frames.
    pub(crate) fn input_bytes(&self, ms: usize) -> usize {
        let frames = u64::from(self.from.rate) * ms as u64 / 1_000;
        usize::try_from(frames)
            .unwrap_or(usize::MAX)
            .saturating_mul(self.from.frame_bytes())
    }

    /// Room for what `samples` makes of any `bytes` bytes of this stream: pieces of one
    /// length make a frame more or less, depending on where between two inputs they start.
    pub(crate) fn room_for(&self, bytes: usize) -> usize {
        self.samples_for(bytes) + usize::from(self.to.channels)
    }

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
