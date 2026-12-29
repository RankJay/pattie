//! A Microphone several apps record at once, for the Recording buffer's tests.

use crate::Ring;
use crate::ffi::*;
use std::mem::MaybeUninit;

/// A Ring and the Recording buffer its recorders share.
pub struct Recording {
    pub ring: Ring,
    state: pattie_recording,
    /// The buffer, between two frames of guards.
    frames: Vec<f32>,
    channels: usize,
}

impl Recording {
    /// What the buffer and the frames around it hold until the core writes there.
    pub const UNWRITTEN: f32 = 1234.5;

    /// A recording that has just started.
    pub fn of(ring: Ring) -> Self {
        let channels = ring.system_channels() as usize;
        let mut recording = Recording {
            ring,
            // SAFETY: a plain C struct of integers and a pointer: all zeros is a valid value,
            // set up by `start` next.
            state: unsafe { MaybeUninit::zeroed().assume_init() },
            frames: vec![Self::UNWRITTEN; (PATTIE_RECORDING_FRAMES as usize + 2) * channels],
            channels,
        };
        recording.start();
        recording
    }

    /// Every app has stopped recording, and one starts again.
    pub fn start(&mut self) {
        let frames = &mut self.frames[self.channels..];
        // SAFETY: the buffer holds the frames the core may use, and lives as long as `state`.
        unsafe { pattie_recording_start(&mut self.state, frames.as_mut_ptr()) };
    }

    /// One app asks for `count` frames at `sample_time`.
    pub fn read(&mut self, sample_time: u64, count: u32) -> Vec<f32> {
        let mut heard = vec![9.0; count as usize * self.channels];
        // SAFETY: started in `of`; `heard` holds `count` frames, and the Ring is attached.
        unsafe {
            pattie_recording_read(
                &mut self.state,
                self.ring.view_mut(),
                sample_time,
                heard.as_mut_ptr(),
                count,
            )
        };
        heard
    }

    /// Whether the core has written only inside the buffer.
    pub fn guard_intact(&self) -> bool {
        let end = self.frames.len() - self.channels;
        let guards = [&self.frames[..self.channels], &self.frames[end..]];
        guards
            .concat()
            .iter()
            .all(|&sample| sample == Self::UNWRITTEN)
    }
}
