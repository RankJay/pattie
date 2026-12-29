//! The Recording buffer by property: any steps, any times, any header.

use super::numbered;
use pattie_conformance::{Recording, Ring};
use proptest::prelude::*;

proptest! {
    /// The app keeps up; two apps record in steps of their own, one behind the other.
    #[test]
    fn every_recorder_hears_every_frame_once_and_in_order(
        channels in 1..=8u16,
        started_at in 0..u64::from(u32::MAX),
        steps in prop::collection::vec((1..900u32, 1..900u32), 1..80),
    ) {
        let mut mic = Recording::of(Ring::with_format(1024, 48_000, channels));
        let (mut ahead, mut behind) = (0u32, 0u32);

        for (first, second) in steps {
            let samples = |from: u32, count: u32| {
                let per_frame = u32::from(channels);
                numbered(from * per_frame + 1, count * per_frame)
            };
            mic.ring.app_write(&samples(ahead, first));
            prop_assert_eq!(mic.read(started_at + u64::from(ahead), first), samples(ahead, first));
            ahead += first;

            let second = second.min(ahead - behind);
            if ahead - behind <= 16_384 {
                let heard = mic.read(started_at + u64::from(behind), second);
                prop_assert_eq!(heard, samples(behind, second));
            }
            behind += second;
        }
        prop_assert_eq!(mic.ring.header().gap_frames, 0);
    }

    /// Whatever times are asked for, and whatever the app writes in the header. It writes no
    /// audio, so anything heard but silence came from outside the Ring or the recording.
    #[test]
    fn no_request_makes_the_core_stray_from_what_the_buffer_holds(
        channels in 1..=8u16,
        capacity in prop_oneof![Just(256u32), Just(65_536u32)],
        requests in prop::collection::vec(
            (prop_oneof![0..40_000u64, any::<u64>(), Just(u64::MAX)], 0..20_000u32, any::<u64>()),
            1..12,
        ),
    ) {
        let mut mic = Recording::of(Ring::with_format(capacity, 48_000, channels));

        for (sample_time, count, written) in requests {
            mic.ring.app_header_mut().write_frames = written;
            let heard = mic.read(sample_time, count);
            prop_assert!(heard.iter().all(|&s| s == 0.0), "heard what nobody wrote");
        }

        prop_assert!(mic.guard_intact() && mic.ring.guard_intact());
    }
}
