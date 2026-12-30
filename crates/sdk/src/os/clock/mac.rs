//! The clock on macOS: CLOCK_UPTIME_RAW, the host time Core Audio stamps with, in
//! nanoseconds. It stops while the Mac sleeps, as `Instant` does.

/// `CLOCK_UPTIME_RAW` in nanoseconds.
pub(super) fn now_ns() -> u64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: an out-parameter; every supported macOS has this clock.
    unsafe { libc::clock_gettime(libc::CLOCK_UPTIME_RAW, &mut ts) };
    ts.tv_sec.unsigned_abs() * 1_000_000_000 + ts.tv_nsec.unsigned_abs()
}

#[cfg(all(test, not(miri)))] // reads the OS clock, which Miri can't
mod tests {
    use super::*;

    /// `mach_absolute_time`, which Core Audio's timestamps are in, in nanoseconds.
    #[expect(
        deprecated,
        reason = "libc points to the mach2 crate; one test needs no crate"
    )]
    fn host_time_ns() -> u64 {
        let mut base = libc::mach_timebase_info { numer: 0, denom: 0 };
        // SAFETY: an out-parameter.
        unsafe { libc::mach_timebase_info(&raw mut base) };
        // SAFETY: no preconditions.
        let ticks = unsafe { libc::mach_absolute_time() };
        let ns = u128::from(ticks) * u128::from(base.numer) / u128::from(base.denom);
        u64::try_from(ns).unwrap_or(u64::MAX)
    }

    #[test]
    fn the_clock_is_the_one_core_audio_stamps_with() {
        let before = host_time_ns();
        let now = now_ns();
        let after = host_time_ns();

        assert!((before..=after).contains(&now), "{before} {now} {after}");
    }
}
