//! Which emptied piece a push reuses.

use super::*;

#[test]
fn a_push_reuses_the_smallest_emptied_piece_that_fits_without_holding_far_more() {
    let (_backend, _mic, playout, _) = setup();
    let empty = |sizes: &[usize]| {
        let mut state = playout.shared.lock();
        for &size in sizes {
            state.queue.push(vec![0.5; size].into());
        }
        state.queue.take_to(&mut vec![0.0; sizes.iter().sum()]);
    };
    let capacity_for = |len: usize| {
        let piece = playout.shared.recycled(len);
        assert!(piece.is_empty());
        piece.capacity()
    };

    empty(&[9_000, 6_000, 7_000, 4_000]);
    assert_eq!(capacity_for(5_000), 6_000, "the smallest that fits");
    empty(&[10_001]);
    assert_eq!(capacity_for(5_000), 5_000, "more than twice what's asked");
    empty(&[10_000]);
    assert_eq!(capacity_for(5_000), 10_000, "twice is still fine");
    empty(&[5_000]);
    assert_eq!(capacity_for(5_000), 5_000);
    assert_eq!(capacity_for(5_000), 5_000, "nothing left to reuse");
    empty(&[8_192]);
    assert_eq!(capacity_for(10), 8_192, "a small push may hold up to 8,192");
}

#[test]
fn waiting_until_idle_gives_the_emptied_pieces_back() {
    let (_backend, _mic, playout, _) = setup();
    let mut state = playout.shared.lock();
    state.queue.push(vec![0.5; 5_000].into());
    state.queue.take_to(&mut vec![0.0; 5_000]);
    drop(state);

    assert!(playout.wait_idle(Instant::now()));

    let (spare, _) = playout.shared.swap_all();
    assert!(spare.queue.spent.is_empty());
    assert!(playout.shared.lock().queue.spent.is_empty());
}
