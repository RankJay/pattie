//! The packets the engine reports written, and when a Pass waits for a missing one.

use super::*;

use pattie_conformance::ffi::{
    pattie_packet_hold, pattie_packet_missing, pattie_packet_report,
    pattie_packet_report_PATTIE_PACKET_ENDED as ENDED,
    pattie_packet_report_PATTIE_PACKET_NEXT as NEXT,
    pattie_packet_report_PATTIE_PACKET_PLAYING as PLAYING,
    pattie_packet_report_PATTIE_PACKET_TOO_EARLY as TOO_EARLY, pattie_packet_reported,
};

/// What reporting `packet` written means while `current` plays.
fn reported(current: u32, packet: u32) -> pattie_packet_report {
    // SAFETY: a pure C function of plain integers: no pointers, no state.
    unsafe { pattie_packet_reported(current, packet) }
}

#[test]
fn only_the_next_packet_is_reported_in_time() {
    let reports = [8, 9, 10, 11, 12, 13].map(|packet| reported(10, packet));

    assert_eq!(reports, [ENDED, ENDED, PLAYING, NEXT, TOO_EARLY, TOO_EARLY]);
}

#[test]
fn reports_are_judged_the_same_where_packet_numbers_start_over() {
    let last = u32::MAX; // day 497 at 10 ms

    let reports = [last - 1, last, 0, 1].map(|packet| reported(last, packet));

    assert_eq!(reports, [ENDED, PLAYING, NEXT, TOO_EARLY]);
    assert_eq!(reported(0, last), ENDED);
}

#[test]
fn a_report_from_far_away_is_on_the_side_it_is_nearer_to() {
    let half_way = 1 << 31; // of all packet numbers

    assert_eq!(reported(10, 10 + half_way), TOO_EARLY);
    assert_eq!(reported(10, 12 + half_way), ENDED);
}

/// Whether the engine skipped `packet`, whose buffer last had `written` reported.
fn missing(shape: &pattie_packet_shape, packet: u32, reports: bool, written: u32) -> bool {
    // SAFETY: a pure C function; the pointer is to a value that outlives the call.
    unsafe { pattie_packet_missing(shape, packet, reports, written) }
}

#[test]
fn a_packet_is_missing_when_its_buffer_still_holds_an_older_one() {
    assert!(missing(&speaker(), 11, true, 9));
    assert!(!missing(&speaker(), 11, true, 11));
}

#[test]
fn nothing_is_missing_from_an_engine_that_never_reports_or_a_one_packet_buffer() {
    assert!(!missing(&speaker(), 11, false, 0));
    assert!(!missing(&shape(PATTIE_KIND_SPEAKER, 1), 11, true, 9));
}

/// How long the Pass that fired at `fired` waits, and since when it has.
fn hold(next_missing: bool, fired: u64, held_since: u64) -> (u64, u64) {
    let mut since = held_since;
    // SAFETY: a pure C function; both pointers are to locals that outlive the call.
    let wait = unsafe { pattie_packet_hold(&speaker(), next_missing, fired, &mut since) };
    (wait, since)
}

#[test]
fn a_pass_goes_on_when_the_next_packet_is_there() {
    assert_eq!(hold(false, START, 0), (0, 0));
    assert_eq!(hold(false, START + 5_000, START), (0, 0)); // written while it waited
}

#[test]
fn a_pass_looks_again_every_half_millisecond_for_a_missing_packet() {
    assert_eq!(hold(true, START, 0), (5_000, START));
    assert_eq!(hold(true, START + 5_000, START), (5_000, START));
}

#[test]
fn a_pass_waits_for_half_a_packet_at_most() {
    let half_a_packet = PACKET_TICKS / 2;

    assert_eq!(hold(true, START + half_a_packet - 1, START), (5_000, START));
    assert_eq!(hold(true, START + half_a_packet, START), (0, 0));
}
