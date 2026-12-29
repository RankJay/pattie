//! Pushed audio reaching the system at its pace, and silence when none is queued.

use super::*;

#[test]
fn wait_idle_waits_until_the_system_has_taken_the_whole_reply_from_the_ring() {
    let (backend, mic, playout, _) = setup();
    playout.push(&[0.5; 480]);
    playout.shared.pump(); // all of it in the Ring, nothing left queued
    let soon = || Instant::now() + Duration::from_millis(20);

    let none_taken = playout.wait_idle(soon());
    backend.system_read(mic.id(), 240);
    playout.shared.pump();
    let half_taken = playout.wait_idle(soon());
    backend.system_read(mic.id(), 240);
    playout.shared.pump();
    let all_taken = playout.wait_idle(soon());

    assert_eq!((none_taken, half_taken, all_taken), (false, false, true));
}

#[test]
fn two_seconds_pushed_at_once_are_all_queued() {
    let (_backend, _mic, playout, _) = setup();

    let added = playout.push(&[0.5; 96_000]);

    assert_eq!((added, playout.queued_frames()), (96_000, 96_000));
}

#[test]
fn a_stereo_playout_counts_frames_not_samples() {
    let backend = FakeBackend::new().unwrap();
    let mic = Device::builder()
        .name("Agent Mic")
        .format(48_000, 2)
        .backend(backend.backend())
        .create()
        .unwrap();
    let stereo = AudioFormat {
        channels: 2,
        ..AudioFormat::DEVICE
    };
    let playout = Playout::manual(mic.inner().clone(), stereo).unwrap();

    let first = playout.push(&[0.5; 960]);
    let second = playout.push(&[0.5; 480]);
    let queued = playout.queued_frames();
    let interrupted = playout.interrupt();

    assert_eq!((first, second, queued), (480, 240, 720));
    assert_eq!(interrupted.discarded_frames, 720);
}

#[test]
fn the_ring_is_kept_at_the_lead_and_the_rest_waits_in_the_queue() {
    let (backend, mic, playout, lead) = setup();
    playout.push(&[0.5; 48_000]);

    playout.shared.pump();
    let first = (mic.stats().buffered_frames, playout.queued_frames());
    backend.system_read(mic.id(), 480);
    playout.shared.pump();
    let second = (mic.stats().buffered_frames, playout.queued_frames());

    assert_eq!(first, (lead, 48_000 - lead));
    assert_eq!(second, (lead, 48_000 - lead - 480));
}

#[test]
fn an_idle_playout_sends_silence_so_listeners_get_no_gap() {
    let (backend, mic, playout, _) = setup();

    // One second of the system pulling 10 ms packets, the feeder keeping up.
    let mut heard = Vec::new();
    for _ in 0..100 {
        playout.shared.pump();
        heard.extend(backend.system_read(mic.id(), 480).unwrap());
    }

    assert_eq!(mic.stats().gap_frames, 0);
    assert!(heard.iter().all(|&sample| sample == 0.0));
}

#[test]
fn starving_the_ring_still_counts_as_gap() {
    let (backend, mic, playout, lead) = setup();
    playout.shared.pump();

    // Nobody feeds while the system takes the lead and one packet more.
    backend.system_read(mic.id(), usize::try_from(lead).unwrap() + 480);

    assert_eq!(mic.stats().gap_frames, 480);
}

#[test]
fn pushes_play_in_order_even_when_a_pass_spans_several_of_them() {
    let (backend, mic, playout, lead) = setup();
    // A ramp in pushes of uneven sizes, smaller and larger than one pass.
    let ramp: Vec<f32> = (0..6_000u16).map(f32::from).collect();
    for piece in ramp.chunks(77).chain(std::iter::once(&[][..])) {
        playout.push(piece);
    }

    let mut heard = Vec::new();
    playout.shared.pump();
    while heard.len() < ramp.len() {
        heard.extend(backend.system_read(mic.id(), 480).unwrap());
        playout.shared.pump();
    }

    assert!(usize::try_from(lead).unwrap() < ramp.len());
    assert_eq!(&heard[..ramp.len()], &ramp[..]);
    assert_eq!(playout.queued_frames(), 0);
}

#[test]
fn a_stereo_frame_split_across_pushes_plays_whole_once_its_last_sample_arrives() {
    let backend = FakeBackend::new().unwrap();
    let mic = Device::builder()
        .name("Agent Mic")
        .format(48_000, 2)
        .backend(backend.backend())
        .create()
        .unwrap();
    let stereo = AudioFormat {
        channels: 2,
        ..AudioFormat::DEVICE
    };
    let playout = Playout::manual(mic.inner().clone(), stereo).unwrap();
    let samples: Vec<f32> = (1..=2_000u16).map(f32::from).collect();

    // Three samples at a time: every other push ends mid-frame.
    let added: usize = samples.chunks(3).map(|piece| playout.push(piece)).sum();
    let mut heard = Vec::new();
    playout.shared.pump();
    while heard.len() < samples.len() {
        heard.extend(backend.system_read(mic.id(), 240).unwrap());
        playout.shared.pump();
    }

    assert_eq!(added, 1_000);
    assert_eq!(&heard[..samples.len()], &samples[..]);
}

#[test]
fn half_a_frame_left_over_does_not_keep_a_playout_from_being_idle() {
    let (backend, mic, playout) = setup_with(2);
    playout.push(&[0.1, 0.2, 0.3]); // one frame and the left half of the next
    playout.shared.pump();

    let not_taken = playout.wait_idle(Instant::now());
    let first = backend.system_read(mic.id(), 1);
    let taken = playout.wait_idle(Instant::now());
    playout.push(&[0.4]); // the half frame isn't lost: its other half makes it play
    let queued = playout.wait_idle(Instant::now());
    playout.shared.pump();
    let in_the_ring = playout.wait_idle(Instant::now());

    assert_eq!(first, Some(vec![0.1, 0.2]));
    assert_eq!((not_taken, taken), (false, true));
    assert_eq!((queued, in_the_ring), (false, false));
}

#[test]
fn the_pieces_the_feeder_empties_are_handed_out_once_to_be_freed() {
    let mut queue = Queue::default();
    queue.push(vec![1.0, 2.0].into());
    queue.push(vec![3.0].into());
    queue.push(vec![4.0, 5.0].into());
    let mut out = [0.0; 4];

    queue.take_to(&mut out); // empties the first two pieces, not the third

    assert_eq!(out, [1.0, 2.0, 3.0, 4.0]);
    let mut other = Queue::default();
    queue.swap_spent(&mut other);
    let spent: Vec<_> = other.spent.iter().map(|piece| &piece.samples).collect();
    assert_eq!(spent, [&vec![1.0, 2.0], &vec![3.0]]);
    // Handed out, not kept: the queue holds no more than what's waiting.
    other.clear();
    queue.swap_spent(&mut other);
    assert!(other.spent.is_empty());
}
