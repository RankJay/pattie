//! Where a stream stands, and where it goes on after a pause.

use super::*;

use pattie_conformance::ffi::{
    pattie_packet_captured, pattie_packet_position, pattie_packet_resume, pattie_packet_schedule,
};

/// The position at `now` of a stream that started at `start` or was paused at `paused` frames.
fn position(shape: &pattie_packet_shape, running: bool, start: u64, paused: u64, now: u64) -> u64 {
    // SAFETY: a pure C function; the pointer is to a value that outlives the call.
    unsafe { pattie_packet_position(shape, running, start, paused, now) }
}

/// The start of a stream paused at `paused` frames that goes on at `now`.
fn resume(shape: &pattie_packet_shape, paused: u64, now: u64) -> u64 {
    // SAFETY: as above.
    unsafe { pattie_packet_resume(shape, paused, now) }
}

#[test]
fn a_running_stream_stands_where_its_start_puts_it_and_a_paused_one_where_it_was() {
    let now = START + 3 * PACKET_TICKS;

    assert_eq!(position(&speaker(), true, START, 77, now), 3 * 480);
    assert_eq!(position(&speaker(), false, START, 77, now), 77);
}

#[test]
fn a_stream_goes_on_from_the_frame_it_was_paused_at() {
    for (sample_rate, tick_hz) in [(48_000, QPC_HZ), (44_100, 24_000_000), (96_000, 3_579_545)] {
        let shape = pattie_packet_shape {
            sample_rate,
            tick_hz,
            ..speaker()
        };
        // The last two starts are before tick 0: they wrap.
        for (paused, now) in [(0, START), (1, START), (1_627, 5), (1 << 40, START)] {
            let start = resume(&shape, paused, now);

            assert_eq!(position(&shape, true, start, 0, now), paused);
        }
    }
}

#[test]
fn a_packet_cut_by_a_pause_has_only_its_remaining_time_to_go() {
    // Three packets and 0.4 of the fourth had played.
    let now = START + 1_000 * PACKET_TICKS;
    let mut start = resume(&speaker(), 3 * 480 + 192, now);

    // SAFETY: a pure C function; both pointers are to locals that outlive the call.
    let pass = unsafe { pattie_packet_schedule(&speaker(), &mut start, 3, 0, now) };

    assert_eq!(pass.wait_100ns, PACKET_TICKS * 6 / 10);
    assert!(!pass.stalled && !pass.late);
}

#[test]
fn a_recorder_reads_the_packet_before_the_one_that_fills() {
    // SAFETY: a pure C function that takes a number.
    let captured = |current| unsafe { pattie_packet_captured(current) };

    assert_eq!(captured(1), 0);
    assert_eq!(captured(1_000), 999);
    assert_eq!(captured(0), u32::MAX, "where the numbers start over");
}
