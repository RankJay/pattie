//! `pattie-cli mic <name>`: a sine tone written to a new Microphone.

use super::stop_on_enter;
use crate::args::DeviceFormat;
use crate::create_error::create_error;
use crate::gap_meter::GapMeter;
use crate::health::health;
use crate::say::say;
use pattie::{Device, Kind};
use std::f32::consts::TAU;
use std::time::{Duration, Instant};

/// The tone is generated 10 ms at a time (a hundredth of a second of frames);
/// `write_paced` decides when each goes in.
const CHUNKS_PER_SECOND: u32 = 100;

/// A writer gap longer than this starves the Ring: how far ahead of the system the SDK
/// writes. On Linux that is a PipeWire pass and a quarter, and its default pass alone is
/// 21.3 ms: with Windows' limit every normal pass counted.
const LEAD: Duration = Duration::from_millis(if cfg!(target_os = "linux") { 26 } else { 20 });

pub fn run_mic(name: &str, hz: f32, format: DeviceFormat) -> Result<(), String> {
    let mic = Device::builder()
        .name(name)
        .kind(Kind::Microphone)
        .format(format.rate, format.channels)
        .create()
        .map_err(|e| create_error("the microphone", e))?;
    let mut tx = mic.writer().map_err(|e| e.to_string())?;
    say(&format!(
        "Microphone \"{name}\" (Device {}, {} Hz, {} channel(s)) is playing a {hz} Hz tone \
         on every channel. Press Enter to stop.",
        mic.id(),
        format.rate,
        format.channels
    ));

    let stop = stop_on_enter();
    let start = Instant::now();
    let mut written: u64 = 0;
    let mut tone = Tone::new(hz, format);
    let mut next_report = Duration::from_secs(1);
    let mut meter = GapMeter::new(LEAD);
    let mut nobody_records = false;

    while stop.get().is_none() {
        meter.tick();
        // The SDK paces it: the Ring stays only the Backend's lead ahead of the
        // system, so nothing is written while nobody records (no Overflow), and a
        // listener who starts recording hears the tone about 20 ms behind.
        let taken = tx
            .write_paced(tone.rest(), Instant::now() + Duration::from_secs(1))
            .map_err(|e| e.to_string())?;
        written += taken as u64;
        // Some left after a whole second: nobody records. The wait until somebody
        // does is not a gap of ours.
        let waited = nobody_records;
        nobody_records = !tone.took(taken);
        if waited || nobody_records {
            meter.pause();
        }
        if start.elapsed() >= next_report {
            let (longest, over) = meter.gaps();
            let read = say(&format!(
                "written {written} frames, {}, writer gaps: longest {:.1} ms, {over} over {} ms",
                health(mic.stats(), format.rate),
                longest.as_secs_f64() * 1000.0,
                LEAD.as_millis()
            ));
            if !read {
                break;
            }
            next_report += Duration::from_secs(1);
        }
    }
    say(&format!(
        "{}; removing \"{name}\".",
        stop.get().unwrap_or(&"Stopped")
    ));
    Ok(())
}

/// A sine, handed out a chunk at a time. What the Ring didn't take comes again:
/// skipping it would put a click in the tone.
struct Tone {
    chunk: Vec<f32>,
    /// Where the samples not taken yet start in `chunk`.
    next: usize,
    channels: usize,
    phase: f32,
    step: f32,
}

impl Tone {
    fn new(hz: f32, format: DeviceFormat) -> Tone {
        let channels = usize::from(format.channels);
        let chunk = vec![0.0f32; (format.rate / CHUNKS_PER_SECOND) as usize * channels];
        Tone {
            next: chunk.len(),
            chunk,
            channels,
            phase: 0.0,
            step: TAU * hz / format.rate as f32,
        }
    }

    /// What to write next: the rest of the last chunk, or a new one.
    fn rest(&mut self) -> &[f32] {
        if self.next == self.chunk.len() {
            for frame in self.chunk.chunks_exact_mut(self.channels) {
                frame.fill(0.2 * self.phase.sin());
                self.phase = (self.phase + self.step) % TAU;
            }
            self.next = 0;
        }
        &self.chunk[self.next..]
    }

    /// `frames` of `rest` went in: whether that was all of it.
    fn took(&mut self, frames: usize) -> bool {
        self.next += frames * self.channels;
        self.next == self.chunk.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chunk_taken_in_part_goes_on_where_it_stopped() {
        let stereo = DeviceFormat {
            rate: 48_000,
            channels: 2,
        };
        let (mut whole, mut parts) = (Tone::new(440.0, stereo), Tone::new(440.0, stereo));
        let mut expected = whole.rest().to_vec();
        assert!(whole.took(480));
        expected.extend(whole.rest());

        let mut heard: Vec<f32> = Vec::new();
        for (frames, all) in [(128, false), (0, false), (352, true), (480, true)] {
            heard.extend(&parts.rest()[..frames * 2]);
            assert_eq!(parts.took(frames), all);
        }

        assert_eq!(heard, expected);
    }
}
