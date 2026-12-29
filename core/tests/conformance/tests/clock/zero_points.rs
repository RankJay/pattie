//! Zero points: the latest whole period macOS asks a Device's clock for (ADR 0032).

use pattie_conformance::ffi::pattie_clock_latest_zero;

/// Apple Silicon's tick rate.
const APPLE_HZ: u64 = 24_000_000;

/// The latest zero point at `elapsed` ticks after a start at tick 1,000, as (frames, ticks
/// after the start), for periods of 16,384 frames.
fn latest_zero(elapsed: u64, sample_rate: u32) -> (u64, u64) {
    // SAFETY: a pure C function of plain integers: no pointers, no state.
    let zero =
        unsafe { pattie_clock_latest_zero(1_000, 1_000 + elapsed, APPLE_HZ, sample_rate, 16_384) };
    (zero.frames, zero.ticks - 1_000)
}

#[test]
fn the_latest_zero_point_moves_on_when_a_period_is_complete() {
    // 16,384 frames at 48 kHz are exactly 8,192,000 ticks.
    assert_eq!(latest_zero(8_191_999, 48_000), (0, 0));
    assert_eq!(latest_zero(8_192_000, 48_000), (16_384, 8_192_000));
}

#[test]
fn a_late_call_gets_the_latest_zero_point_not_the_next_one() {
    assert_eq!(latest_zero(30_000_000, 48_000), (49_152, 24_576_000));
}

#[test]
fn zero_points_that_fall_between_ticks_never_drift() {
    // At 44.1 kHz a period is 8,916,462.585... ticks; a million of them, 8,916,462,585,034.01...
    assert_eq!(latest_zero(8_916_463, 44_100), (16_384, 8_916_463));
    assert_eq!(
        latest_zero(8_916_462_585_035, 44_100),
        (16_384_000_000, 8_916_462_585_035)
    );
}
