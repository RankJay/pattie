//! The Converter's stages, input bytes to output samples: decode, mix down,
//! resample, mix up.

use super::Converter;
use super::codecs::decode_into;

/// The most samples a working buffer keeps between calls: a second at 96 kHz
/// and 8 channels.
const SCRATCH_SAMPLES: usize = 96_000 * 8;

impl Converter {
    /// About how many samples `samples` makes of `bytes` input bytes: room to
    /// reserve, not a promise.
    pub(crate) fn samples_for(&self, bytes: usize) -> usize {
        let frames = bytes / self.from.frame_bytes() + 1;
        let rate = frames as u64 * u64::from(self.to.rate) / u64::from(self.from.rate) + 1;
        usize::try_from(rate).unwrap_or(0) * usize::from(self.to.channels)
    }

    /// As `samples`, appending to `out`.
    pub(crate) fn samples_into(&mut self, input: &[u8], out: &mut Vec<f32>) {
        if self.resamplers.is_empty() && self.from.channels == self.to.channels {
            // Only the encoding changes (or nothing): decode straight into `out`,
            // with no working buffer and no second copy.
            self.decode(input, out);
            return;
        }
        let mut decoded = std::mem::take(&mut self.decoded);
        decoded.clear();
        self.decode(input, &mut decoded);
        self.mix_and_resample(&mut decoded, out);
        // A working buffer keeps at most a second of the largest format (3 MB),
        // so one long push doesn't hold its size for the stream's lifetime.
        if decoded.capacity() > SCRATCH_SAMPLES {
            decoded = Vec::new();
        }
        self.decoded = decoded;
        if self.channel.capacity() > SCRATCH_SAMPLES {
            self.channel = Vec::new();
        }
        for resampled in &mut self.resampled {
            if resampled.capacity() > SCRATCH_SAMPLES {
                *resampled = Vec::new();
            }
        }
    }

    /// Appends the whole frames of `input` (after a frame split across calls)
    /// to `out` as floats, keeping what's left of a frame for the next call.
    fn decode(&mut self, input: &[u8], out: &mut Vec<f32>) {
        let frame_bytes = self.from.frame_bytes();
        let encoding = self.from.encoding;
        // A frame split across calls first; then straight from `input`, keeping
        // only what's left of a frame at its end (no copy of the whole input).
        let mut input = input;
        if !self.pending.is_empty() {
            let take = (frame_bytes - self.pending.len()).min(input.len());
            self.pending.extend_from_slice(&input[..take]);
            input = &input[take..];
            if self.pending.len() < frame_bytes {
                return;
            }
            decode_into(encoding, &self.pending, out);
            self.pending.clear();
        }
        let whole = input.len() / frame_bytes * frame_bytes;
        decode_into(encoding, &input[..whole], out);
        self.pending.extend_from_slice(&input[whole..]);
    }

    /// Mixes `decoded` down or up and resamples it, appending the result to
    /// `out`. Mixing down happens in place, in `decoded`.
    fn mix_and_resample(&mut self, decoded: &mut Vec<f32>, out: &mut Vec<f32>) {
        // Fewer channels first (less to resample), more channels last.
        let (from, to) = (
            usize::from(self.from.channels),
            usize::from(self.to.channels),
        );
        if from > 1 && to == 1 {
            #[expect(clippy::cast_precision_loss, reason = "at most 8 channels")]
            let share = 1.0 / from as f32;
            // In place: frame i is read before sample i is written over it.
            let frames = decoded.len() / from;
            for i in 0..frames {
                decoded[i] = decoded[i * from..(i + 1) * from].iter().sum::<f32>() * share;
            }
            decoded.truncate(frames);
        }
        if from == 1 && to > 1 {
            // Mono, resampled if need be, then copied to every channel.
            if !self.resamplers.is_empty() {
                self.resample(decoded);
            }
            let mono = if self.resamplers.is_empty() {
                &*decoded
            } else {
                &self.resampled[0]
            };
            let at = out.len();
            out.resize(at + mono.len() * to, 0.0);
            for (frame, &sample) in out[at..].chunks_exact_mut(to).zip(mono) {
                frame.fill(sample);
            }
        } else if self.resamplers.is_empty() {
            out.extend_from_slice(decoded);
        } else {
            self.resample(decoded);
            match self.resampled.as_slice() {
                [mono] => out.extend_from_slice(mono),
                channels => {
                    let frames = channels.iter().map(Vec::len).min().unwrap_or(0);
                    let at = out.len();
                    out.resize(at + frames * channels.len(), 0.0);
                    for (c, channel) in channels.iter().enumerate() {
                        // `skip`, not `[at + c..]`: a call that completes no
                        // frame leaves nothing past `at` to start a channel at.
                        for (slot, &sample) in out[at..]
                            .iter_mut()
                            .skip(c)
                            .step_by(channels.len())
                            .zip(&channel[..frames])
                        {
                            *slot = sample;
                        }
                    }
                }
            }
        }
    }

    /// Resamples interleaved audio, each channel through its own resampler, into
    /// `resampled` (one buffer per channel, replaced).
    fn resample(&mut self, audio: &[f32]) {
        let channels = self.resamplers.len();
        for (c, (resampler, output)) in self
            .resamplers
            .iter_mut()
            .zip(&mut self.resampled)
            .enumerate()
        {
            output.clear();
            if channels == 1 {
                resampler.process_into(audio, output);
            } else {
                self.channel.clear();
                self.channel
                    .extend(audio.iter().skip(c).step_by(channels).copied());
                resampler.process_into(&self.channel, output);
            }
        }
    }
}
