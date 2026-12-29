//! One push in the Playout's queue: samples, and for a long push of bytes, the
//! bytes the feeder has still to convert.

use crate::Converter;

/// How much input the feeder converts at a time: about what one pass takes.
const SLICE_MS: usize = 10;

/// One push. The app's thread makes it and frees it; the feeder only empties it.
pub(super) struct Piece {
    /// Samples ready for the Ring.
    pub(super) samples: Vec<f32>,
    /// What comes after them; `None` where the push was converted at once.
    rest: Option<Box<Rest>>,
}

/// The part of a long push still in the playout's input format.
struct Rest {
    bytes: Vec<u8>,
    /// Bytes already converted.
    at: usize,
    /// Bytes converted at a time, a whole number of frames.
    slice: usize,
    /// Samples still to come from the bytes after `at`. Fewer than those bytes
    /// give where the push went past the queue's limit.
    left: usize,
    /// The stream's state at `at`. The piece has its own, so a push, a refusal or
    /// an interrupt after it changes nothing here.
    converter: Converter,
}

impl Piece {
    /// A long push: copies its first `most` bytes to convert later, and moves
    /// `converter` on as if it had converted all of `bytes`.
    ///
    /// The first slice is converted here, on the app's thread. That also grows the
    /// buffers to the size every later slice needs, so the feeder never allocates.
    pub(super) fn later(bytes: &[u8], most: usize, converter: &mut Converter) -> Piece {
        let own = converter.fork();
        let slice = converter.input_bytes(SLICE_MS);
        let mut piece = Piece {
            samples: Vec::with_capacity(converter.room_for(slice)),
            rest: Some(Box::new(Rest {
                left: converter.advance_past(bytes),
                bytes: bytes[..bytes.len().min(most)].to_vec(),
                at: 0,
                slice,
                converter: own,
            })),
        };
        piece.convert_next();
        piece
    }

    /// Bytes it holds to convert later.
    #[cfg(test)]
    pub(super) fn held(&self) -> usize {
        self.rest.as_ref().map_or(0, |rest| rest.bytes.len())
    }

    /// Samples in it: those ready and those still to be converted.
    pub(super) fn len(&self) -> usize {
        self.samples.len() + self.rest.as_ref().map_or(0, |rest| rest.left)
    }

    /// Keeps the first `len` samples. Frees nothing.
    pub(super) fn truncate(&mut self, len: usize) {
        self.samples.truncate(len);
        if let Some(rest) = &mut self.rest {
            rest.left = rest.left.min(len - self.samples.len());
        }
    }

    /// Replaces `samples`, all taken, with the next slice's. False if there are
    /// no more.
    pub(super) fn convert_next(&mut self) -> bool {
        let Some(rest) = &mut self.rest else {
            return false;
        };
        self.samples.clear();
        while self.samples.is_empty() && rest.left > 0 && rest.at < rest.bytes.len() {
            let end = rest.bytes.len().min(rest.at + rest.slice);
            let slice = &rest.bytes[rest.at..end];
            rest.converter.samples_into(slice, &mut self.samples);
            rest.at = end;
            self.samples.truncate(rest.left);
            rest.left -= self.samples.len();
        }
        !self.samples.is_empty()
    }
}

impl From<Vec<f32>> for Piece {
    fn from(samples: Vec<f32>) -> Piece {
        Piece {
            samples,
            rest: None,
        }
    }
}
