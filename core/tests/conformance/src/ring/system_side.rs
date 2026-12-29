//! The system side of a standalone Ring: what a Shell does to it.

use super::Ring;
use crate::ffi::*;

impl Ring {
    /// For the parts of the core that read a Ring themselves.
    pub(crate) fn view_mut(&mut self) -> &mut pattie_ring {
        &mut self.view
    }

    /// The system side puts frames in, as Windows plays audio to a Speaker.
    pub fn system_write(&mut self, src: &[f32]) {
        let frames = self.whole_frames(src.len());
        // SAFETY: `view` was attached to `self.memory`, which lives as long as it; the slice holds
        // `frames` whole frames.
        unsafe { pattie_ring_write(&mut *self.view, src.as_ptr(), frames) };
    }

    /// The system side's own idea of the channels (its private copy, never the
    /// app's header), and a sample count as whole frames of them.
    pub fn system_channels(&self) -> u32 {
        self.view.channels
    }

    /// The system side's own idea of the sample rate, through the core's accessor.
    pub fn system_sample_rate(&self) -> u32 {
        // SAFETY: the view is attached and lives as long as `self`.
        unsafe { pattie_ring_sample_rate(&*self.view) }
    }

    fn whole_frames(&self, samples: usize) -> u32 {
        let channels = self.view.channels.max(1) as usize;
        assert_eq!(samples % channels, 0, "whole frames only");
        (samples / channels) as u32
    }

    /// The system side takes frames out, as Windows pulls audio from a Microphone.
    pub fn system_read(&mut self, dst: &mut [f32]) {
        let frames = self.whole_frames(dst.len());
        // SAFETY: `view` was attached to `self.memory`, which lives as long as it; the slice holds
        // `frames` whole frames.
        unsafe { pattie_ring_read(&mut *self.view, dst.as_mut_ptr(), frames) };
    }

    /// As `system_read`, when Windows streams the Microphone as 16-bit PCM.
    pub fn system_read_pcm16(&mut self, dst: &mut [i16]) {
        let frames = self.whole_frames(dst.len());
        // SAFETY: as in `system_read`.
        unsafe { pattie_ring_read_pcm16(&mut *self.view, dst.as_mut_ptr(), frames) };
    }

    /// As `system_write`, when Windows plays 16-bit PCM to a Speaker.
    pub fn system_write_pcm16(&mut self, src: &[i16]) {
        let frames = self.whole_frames(src.len());
        // SAFETY: as in `system_write`.
        unsafe { pattie_ring_write_pcm16(&mut *self.view, src.as_ptr(), frames) };
    }

    /// The system side sends `frames` of silence, as when the engine skipped a Speaker's packet.
    pub fn system_write_silence(&mut self, frames: u32) {
        // SAFETY: the view is attached and lives as long as `self`.
        unsafe { pattie_ring_write_silence(&mut *self.view, frames) };
    }

    /// After a Microphone pass: the system side publishes its read position at `ns`.
    pub fn system_publish_read_clock(&mut self, ns: u64) {
        // SAFETY: `view` was attached to `self.memory`, which lives as long as it.
        unsafe { pattie_ring_publish_read_clock(&mut *self.view, ns) };
    }

    /// After a Speaker pass: the system side publishes its write position at `ns`.
    pub fn system_publish_write_clock(&mut self, ns: u64) {
        // SAFETY: `view` was attached to `self.memory`, which lives as long as it.
        unsafe { pattie_ring_publish_write_clock(&mut *self.view, ns) };
    }

    /// The system side of a Speaker starts over on the same memory, with counters of its own.
    pub fn system_restarts_writing(&mut self) {
        self.attach_again();
        // SAFETY: `view` was just attached to `self.memory`, which lives as long as it.
        unsafe { pattie_ring_resume_write(&mut *self.view) };
    }

    /// The system side of a Microphone starts over on the same memory.
    pub fn system_restarts_reading(&mut self) {
        self.attach_again();
        // SAFETY: as in `system_restarts_writing`.
        unsafe { pattie_ring_resume_read(&mut *self.view) };
    }

    fn attach_again(&mut self) {
        let memory_len = self.memory.len();
        // SAFETY: as in `attach_memory`; the old view is overwritten, and nothing else uses it.
        let status =
            unsafe { pattie_ring_attach(&mut *self.view, self.memory.as_mut_ptr(), memory_len) };
        assert_eq!(status, PATTIE_OK, "attach failed");
    }

    /// The system side's Gap and Overflow totals, through the core's accessor.
    pub fn system_losses(&self) -> (u64, u64) {
        let (mut gap, mut overflow) = (0u64, 0u64);
        // SAFETY: the view is attached and lives as long as `self`.
        unsafe { pattie_ring_losses(&*self.view, &mut gap, &mut overflow) };
        (gap, overflow)
    }

    /// As `system_skip_stale`, returning how many frames were skipped.
    pub fn system_skip_stale_counted(&mut self, keep_frames: u32) -> u64 {
        // SAFETY: the view is attached and lives as long as `self`.
        unsafe { pattie_ring_skip_stale(&mut *self.view, keep_frames) }
    }

    /// A recording starts: the system side drops stale Microphone audio, keeping at
    /// most `keep_frames` of the newest (ADR 0014).
    pub fn system_skip_stale(&mut self, keep_frames: u32) {
        // SAFETY: `view` was attached to `self.memory`, which lives as long as it.
        unsafe { pattie_ring_skip_stale(&mut *self.view, keep_frames) };
    }
}
