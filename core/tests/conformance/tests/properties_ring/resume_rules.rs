//! A system side that resumes on a Ring whose counters the app may have forged (ADR 0032).

use super::*;

proptest! {
    #[test]
    fn a_system_side_that_resumes_from_counters_the_app_forged_stays_inside_the_ring(
        capacity in capacity(),
        channels in 1..=8u16,
        (write, read) in (counter(), counter()),
        (app_write, app_read) in (counter(), counter()),
        passes in prop::collection::vec(0..1100usize, 1..20),
    ) {
        let mut ring = Ring::with_format(capacity, 48_000, channels);
        ring.app_header_mut().write_frames = write;
        ring.app_header_mut().read_frames = read;

        ring.system_restarts_writing();
        for &frames in &passes {
            ring.system_write(&vec![0.5f32; frames * usize::from(channels)]);
        }
        prop_assert!(ring.guard_intact(), "a write went past the Ring");

        ring.app_header_mut().read_frames = app_read;
        ring.system_restarts_reading();
        ring.app_header_mut().write_frames = app_write;
        for &frames in &passes {
            let mut heard = vec![0.0f32; frames * usize::from(channels)];
            ring.system_read(&mut heard);
            // Silence, or what the Ring was filled with: never the guard past its end.
            prop_assert!(heard.iter().all(|&s| s == 0.0 || s == 0.5), "a read went past the Ring");
        }
    }
}
