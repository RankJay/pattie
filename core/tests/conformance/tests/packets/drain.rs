//! Which packets a Speaker's Pass drains, and the time it is stamped with.

use super::*;

use pattie_conformance::ffi::{pattie_packet_drain_count, pattie_packet_stamp_ns};

/// How many packets the Pass at `current` drains from `next_drain` on, and whether that
/// includes the one after `current`, whose buffer last had `written` reported.
fn drain(shape: &pattie_packet_shape, next_drain: u32, current: u32, written: u32) -> (u32, bool) {
    let mut early = false;
    // SAFETY: a pure C function; both pointers are to locals that outlive the call.
    let count =
        unsafe { pattie_packet_drain_count(shape, next_drain, current, written, &mut early) };
    (count, early)
}

#[test]
fn a_pass_drains_the_next_packet_early_once_it_is_reported() {
    assert_eq!(drain(&speaker(), 11, 10, 11), (1, true)); // 10 went a packet ago
    assert_eq!(drain(&speaker(), 10, 10, 11), (2, true)); // 10 was not early: both go
}

#[test]
fn a_pass_drains_no_further_than_the_current_packet_when_the_next_is_not_reported() {
    assert_eq!(drain(&speaker(), 10, 10, 9), (1, false));
    assert_eq!(drain(&speaker(), 11, 10, 9), (0, false)); // it went a packet ago
}

#[test]
fn a_pass_whose_packets_are_all_drained_drains_none() {
    // Two past its turn can't happen, and must not become four billion packets.
    assert_eq!(drain(&speaker(), 12, 10, 9), (0, false));
}

#[test]
fn a_one_packet_buffer_is_never_drained_early() {
    let one_packet = shape(PATTIE_KIND_SPEAKER, 1);

    assert_eq!(drain(&one_packet, 10, 10, 11), (1, false));
}

#[test]
fn every_packet_is_drained_once_and_in_order_where_numbers_start_over() {
    let mut next = u32::MAX - 3;
    let mut drained = Vec::new();

    for (pass, current) in (0..8).map(|n| (n, (u32::MAX - 3).wrapping_add(n))) {
        // The engine reports two packets in three before the Pass.
        let written = current
            .wrapping_add(1)
            .wrapping_sub(u32::from(pass % 3 == 2) * 2);
        for _ in 0..drain(&speaker(), next, current, written).0 {
            drained.push(next);
            next = next.wrapping_add(1);
        }
    }

    let all: Vec<u32> = (0..9).map(|n| (u32::MAX - 3).wrapping_add(n)).collect();
    assert_eq!(drained, all[..drained.len()]);
    assert!(drained.len() >= 8); // the last Pass's own packet is in it
}

/// The time published after a Pass that got `ahead` packets past the current one.
fn stamp_ns(shape: &pattie_packet_shape, ahead: u32, now: u64) -> u64 {
    // SAFETY: a pure C function; the pointer is to a value that outlives the call.
    unsafe { pattie_packet_stamp_ns(shape, ahead, now) }
}

#[test]
fn a_pass_is_stamped_now_or_a_packet_later_when_it_drained_early() {
    let now = 123_456_789;

    let stamps = [0, 1].map(|ahead| stamp_ns(&speaker(), ahead, now));

    assert_eq!(stamps, [12_345_678_900, 12_345_678_900 + 10_000_000]);
}
