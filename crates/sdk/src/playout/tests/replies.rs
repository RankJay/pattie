//! Replies the app names (`push_reply`): a stall never splits one, and two
//! never merge.

use super::interrupt::play;
use super::*;

fn key(reply: &str) -> Option<String> {
    Some(reply.to_owned())
}

#[test]
fn a_named_reply_goes_on_after_its_producer_stalls() {
    let (backend, mic, playout, lead) = setup();
    let lead = usize::try_from(lead).unwrap();
    playout.push_reply("item_1", &[0.5; 4_800]);
    playout.shared.pump();
    play(&backend, &mic, &playout, 4_800 + lead); // all of it, then a stall

    playout.push_reply("item_1", &[0.25; 9_600]);
    play(&backend, &mic, &playout, lead + 1_200); // silence, then 1,200 more
    let cut = playout.interrupt();

    assert_eq!(cut.reply, key("item_1"));
    assert_eq!(cut.heard_frames, 6_000, "heard runs on across the stall");
}

#[test]
fn a_reply_pushed_while_the_last_plays_is_its_own() {
    let (backend, mic, playout, lead) = setup();
    playout.push_reply("item_1", &[0.5; 4_800]);
    playout.push_reply("item_2", &[0.25; 4_800]);
    playout.shared.pump();
    play(&backend, &mic, &playout, 2_400);

    assert_eq!(
        playout.interrupt(),
        Interrupted {
            reply: key("item_1"),
            heard_frames: 2_400,
            discarded_frames: 9_600 - 2_400 - lead,
            rate: 48_000,
        }
    );
}

#[test]
fn the_reply_reported_is_the_one_being_heard() {
    let (backend, mic, playout, _) = setup();
    playout.push_reply("item_1", &[0.5; 4_800]);
    playout.push_reply("item_2", &[0.25; 4_800]);
    playout.shared.pump();
    play(&backend, &mic, &playout, 4_800 + 2_400); // all of 1, half of 2

    let cut = playout.interrupt();

    assert_eq!(cut.reply, key("item_2"));
    assert_eq!(cut.heard_frames, 2_400);
}

#[test]
fn a_named_reply_played_out_is_reported_heard_in_full() {
    let (backend, mic, playout, lead) = setup();
    playout.push_reply("item_1", &[0.5; 4_800]);
    playout.shared.pump();
    play(
        &backend,
        &mic,
        &playout,
        4_800 + usize::try_from(lead).unwrap(),
    );

    assert!(playout.wait_idle(std::time::Instant::now()));
    let cut = playout.interrupt();

    assert_eq!(cut.reply, key("item_1"));
    assert_eq!(cut.heard_frames, 4_800);
}

#[test]
fn after_an_interrupt_the_same_name_starts_a_new_reply() {
    let (backend, mic, playout, lead) = setup();
    let lead = usize::try_from(lead).unwrap();
    playout.push_reply("item_1", &[0.5; 9_600]);
    playout.shared.pump();
    play(&backend, &mic, &playout, 4_800);
    playout.interrupt();
    play(&backend, &mic, &playout, lead); // the cut reply's lead plays out

    playout.push_reply("item_1", &[0.25; 9_600]);
    play(&backend, &mic, &playout, lead + 1_200);

    assert_eq!(playout.interrupt().heard_frames, 1_200);
}

#[test]
fn unnamed_audio_after_a_named_reply_is_a_new_reply() {
    let (backend, mic, playout, _) = setup();
    playout.push_reply("item_1", &[0.5; 4_800]);
    playout.push(&[0.25; 4_800]);
    playout.shared.pump();
    play(&backend, &mic, &playout, 4_800 + 1_200);

    let cut = playout.interrupt();

    assert_eq!(cut.reply, None);
    assert_eq!(cut.heard_frames, 1_200);
}

#[test]
fn a_reply_that_starts_partway_through_a_pass_is_heard_from_where_it_starts() {
    let (backend, mic, playout, _) = setup();
    playout.push_reply("item_1", &[0.5; 200]);
    playout.push_reply("item_2", &[0.25; 200]);
    playout.shared.pump(); // one pass takes both: item_2 starts 200 frames in
    backend.system_read(mic.id(), 300).unwrap();

    assert_eq!(
        playout.interrupt(),
        Interrupted {
            reply: key("item_2"),
            heard_frames: 100,
            discarded_frames: 0,
            rate: 48_000,
        }
    );
}

#[test]
fn a_reply_that_never_pauses_keeps_one_piece_however_long_it_plays() {
    let (backend, mic, playout, lead) = setup();
    let pieces = || playout.shared.lock().replies[0].pieces.len();
    playout.push(&[0.5; 48_000]);
    playout.shared.pump();
    play(&backend, &mic, &playout, 24_000); // 50 passes, no silence between
    let playing = pieces();

    play(&backend, &mic, &playout, 24_000 + 480); // to the end, then silence
    let cut_short = playout.interrupt();

    assert_eq!(playing, 1);
    assert_eq!(cut_short.heard_frames, 48_000);
    assert!(lead > 480, "more than one pass fed it");
}

#[test]
fn half_a_frame_at_the_end_of_a_reply_does_not_swap_the_next_ones_channels() {
    let (backend, mic, playout) = setup_with(2);

    playout.push_reply("item_1", &[0.1, 0.2, 0.3]); // ends on a left sample
    let added = playout.push_reply("item_2", &[0.5, 0.6, 0.7, 0.8]);
    playout.shared.pump();
    let heard = backend.system_read(mic.id(), 3);

    assert_eq!(added, 2);
    assert_eq!(heard, Some(vec![0.1, 0.2, 0.5, 0.6, 0.7, 0.8]));
    assert_eq!(playout.interrupt().heard_frames, 2, "all of item_2");
}

#[test]
fn a_part_of_a_frame_pushed_in_several_pieces_is_dropped_whole() {
    let (backend, mic, playout) = setup_with(4);
    let last = [0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7]; // a frame and three quarters

    for sample in last {
        playout.push_reply("item_1", &[sample]);
    }
    playout.push_reply("item_2", &[0.9; 4]);
    playout.shared.pump();
    let heard = backend.system_read(mic.id(), 2);

    assert_eq!(heard, Some(vec![0.1, 0.2, 0.3, 0.4, 0.9, 0.9, 0.9, 0.9]));
    assert_eq!(playout.queued_frames(), 0);
}

#[test]
fn pushing_nothing_starts_no_reply() {
    let (backend, mic, playout) = setup_with(2);
    playout.push_reply("item_1", &[0.1, 0.2, 0.3]);

    let added = playout.push_reply("item_2", &[]);
    playout.push_reply("item_1", &[0.4]); // still the reply being pushed
    playout.shared.pump();
    let heard = backend.system_read(mic.id(), 2);
    let cut = playout.interrupt();

    assert_eq!(added, 0);
    assert_eq!(heard, Some(vec![0.1, 0.2, 0.3, 0.4]));
    assert_eq!((cut.reply, cut.heard_frames), (key("item_1"), 2));
}
