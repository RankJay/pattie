//! When the next Pass fires.

use super::*;

use pattie_conformance::ffi::{pattie_packet_pass, pattie_packet_schedule};

/// Schedules the Pass completing packet `done + 1`, the one before having completed at
/// `completed` (0: none since the start); returns the stream's start and the Pass.
fn schedule(
    shape: &pattie_packet_shape,
    done: u64,
    completed: u64,
    now: u64,
) -> (u64, pattie_packet_pass) {
    let mut start = START;
    // SAFETY: a pure C function; both pointers are to locals that outlive the call.
    let pass = unsafe { pattie_packet_schedule(shape, &mut start, done, completed, now) };
    (start, pass)
}

fn pass(due_ticks: u64, wait_100ns: u64) -> pattie_packet_pass {
    pattie_packet_pass {
        due_ticks,
        wait_100ns,
        stalled: false,
        late: false,
        spaced: false,
    }
}

#[test]
fn a_pass_on_time_waits_until_its_packet_ends() {
    for shape in [microphone(), speaker()] {
        let completed = START + 3 * PACKET_TICKS + 10;
        let due = START + 4 * PACKET_TICKS;

        let next = schedule(&shape, 3, completed, completed + 20);

        assert_eq!(next, (START, pass(due, PACKET_TICKS - 30)));
    }
}

#[test]
fn the_wait_is_in_100_ns_units_at_any_counter_rate() {
    let shape = pattie_packet_shape {
        tick_hz: 24_000_000, // the counter of Arm machines
        ..speaker()
    };

    let (_, next) = schedule(&shape, 0, 0, START);

    assert_eq!(next, pass(START + 240_000, 100_000)); // 10 ms
}

#[test]
fn a_speaker_that_is_behind_fires_at_once() {
    let now = START + 4 * PACKET_TICKS + 1; // packet 4 should have ended a tick ago

    let next = schedule(&speaker(), 3, now, now);

    let late = pattie_packet_pass {
        late: true,
        ..pass(START + 4 * PACKET_TICKS, 0)
    };
    assert_eq!(next, (START, late));
}

#[test]
fn a_microphone_that_is_behind_leaves_half_a_packet_between_passes() {
    let completed = START + 4 * PACKET_TICKS + 1;

    let next = schedule(&microphone(), 3, completed, completed + 100);

    let spaced = pattie_packet_pass {
        late: true,
        spaced: true,
        ..pass(START + 4 * PACKET_TICKS, PACKET_TICKS / 2 - 100)
    };
    assert_eq!(next, (START, spaced));
}

#[test]
fn a_microphone_pass_is_spaced_only_when_due_sooner_than_half_a_packet() {
    let due = START + 4 * PACKET_TICKS;
    let half_a_packet_before = due - PACKET_TICKS / 2;

    let spaced = [half_a_packet_before, half_a_packet_before + 1]
        .map(|completed| schedule(&microphone(), 3, completed, completed).1);

    assert_eq!(spaced[0], pass(due, PACKET_TICKS / 2));
    let one_tick_later = pattie_packet_pass {
        spaced: true,
        ..pass(due, PACKET_TICKS / 2)
    };
    assert_eq!(spaced[1], one_tick_later);
}

#[test]
fn a_microphones_first_pass_and_a_one_packet_buffer_are_never_spaced() {
    let now = START + PACKET_TICKS + 1;

    let first = schedule(&microphone(), 0, 0, now).1;
    let one_packet = schedule(&shape(PATTIE_KIND_MICROPHONE, 1), 0, now, now).1;

    let at_once = pattie_packet_pass {
        late: true,
        ..pass(START + PACKET_TICKS, 0)
    };
    assert_eq!([first, one_packet], [at_once, at_once]);
}

#[test]
fn a_late_microphone_catches_up_at_two_passes_a_packet() {
    // 25 ms late, then every timer fires on the dot.
    let mut now = START + PACKET_TICKS + 250_000;
    let mut start = START;
    let mut behind = Vec::new();

    for done in 1..=8 {
        // SAFETY: a pure C function; both pointers are to locals that outlive the call.
        let next = unsafe { pattie_packet_schedule(&microphone(), &mut start, done, now, now) };
        now += next.wait_100ns; // a tick is 100 ns here
        behind.push((now - next.due_ticks) / 10_000);
    }

    assert_eq!(start, START); // no audio skipped: it is within the two packets
    assert_eq!(behind, [20, 15, 10, 5, 0, 0, 0, 0]); // ms
}

#[test]
fn a_stalled_stream_moves_its_start_and_is_due_now() {
    let an_hour_later = START + 3_600 * QPC_HZ;

    let (start, next) = schedule(&speaker(), 3, START + 3 * PACKET_TICKS, an_hour_later);

    let stalled = pattie_packet_pass {
        stalled: true,
        late: true,
        ..pass(an_hour_later, 0)
    };
    assert_eq!(next, stalled);
    assert_eq!(start, an_hour_later - 4 * PACKET_TICKS);
}
