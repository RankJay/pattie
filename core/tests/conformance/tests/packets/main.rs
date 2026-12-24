//! Packets: when the next Pass fires and which packets it moves (ADR 0002, ADR 0008).

use pattie_conformance::ffi::{PATTIE_KIND_MICROPHONE, PATTIE_KIND_SPEAKER, pattie_packet_shape};

mod drain;
mod pause;
mod report;
mod schedule;

/// The usual Windows performance-counter rate.
const QPC_HZ: u64 = 10_000_000;
/// One 10 ms packet at 48 kHz, in ticks.
const PACKET_TICKS: u64 = 100_000;
/// When the test streams start: any tick reading but 0.
const START: u64 = 7_000_000;

/// A stream of 10 ms packets at 48 kHz, in a buffer of `count` packets.
fn shape(kind: u32, count: u32) -> pattie_packet_shape {
    pattie_packet_shape {
        kind,
        count,
        frames: 480,
        sample_rate: 48_000,
        tick_hz: QPC_HZ,
    }
}

fn microphone() -> pattie_packet_shape {
    shape(PATTIE_KIND_MICROPHONE, 2)
}

fn speaker() -> pattie_packet_shape {
    shape(PATTIE_KIND_SPEAKER, 2)
}
