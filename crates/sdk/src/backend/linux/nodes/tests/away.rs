//! While PipeWire is away: retries build no new context, ask for what the first stream
//! asked for, and leave nothing behind.

use super::*;

/// Loses PipeWire and returns once the node has tried its kept context `tries` times.
fn go_away(script: &Script, tries: u32) {
    script.away.store(true, Ordering::Release);
    script.lose();
    let since = std::time::Instant::now();
    while script.counts.tries.load(Ordering::Acquire) < tries {
        assert!(since.elapsed() < LONG, "no retries on a kept context");
        std::thread::yield_now();
    }
}

/// PipeWire comes back; returns at the first stream that connects.
fn come_back(script: &Script, connects: &Receiver<u32>) {
    assert_eq!(connects.recv_timeout(LONG), Ok(2)); // the refused one, before it was back
    script.away.store(false, Ordering::Release);
    assert_eq!(connects.recv_timeout(LONG), Ok(3));
}

/// Contexts, connections and copies of the properties that are still there.
fn left(script: &Script) -> [i32; 3] {
    let counts = &script.counts;
    [&counts.contexts, &counts.connections, &counts.properties]
        .map(|count| count.load(Ordering::Acquire))
}

#[test]
fn retries_share_one_context_and_so_does_the_stream_that_comes_back() {
    let (_mic, script, connects) = microphone(0, 0);

    go_away(&script, 5);
    come_back(&script, &connects);

    // The first stream and the refused one.
    assert_eq!(script.counts.own_contexts.load(Ordering::Acquire), 2);
    assert_eq!(script.counts.contexts_made.load(Ordering::Acquire), 1);
}

#[test]
fn a_second_time_away_uses_the_same_context_and_closes_the_first_connection() {
    let (_mic, script, connects) = microphone(0, 0);
    go_away(&script, 2);
    come_back(&script, &connects);

    let tried = script.counts.tries.load(Ordering::Acquire);
    go_away(&script, tried + 2);

    assert_eq!(script.counts.contexts_made.load(Ordering::Acquire), 1);
    assert_eq!(script.counts.connections.load(Ordering::Acquire), 0);
}

#[test]
fn closing_while_pipewire_is_away_leaves_nothing_behind() {
    let (mic, script, _connects) = microphone(0, 0);
    go_away(&script, 3);

    drop(mic);

    assert_eq!(left(&script), [0, 0, 0]);
}

#[test]
fn closing_after_pipewire_came_back_leaves_nothing_behind() {
    let (mic, script, connects) = microphone(0, 0);
    go_away(&script, 3);
    come_back(&script, &connects);

    drop(mic);

    assert_eq!(left(&script), [0, 0, 0]);
}

/// PipeWire takes the connection and exits before it answers: `connect` waits for an
/// answer or an error, so it must see one.
#[test]
fn a_connection_lost_while_connecting_counts_as_an_error() {
    let (_mic, script, _connects) = microphone(0, 0);
    let data = script.stream.load(Ordering::Acquire);
    // SAFETY: `data` is the node's Shared, which the test keeps alive.
    let shared = unsafe { &*data.cast::<Shared>() };
    let changed = callbacks::EVENTS.state_changed.unwrap();

    // Under the loop's lock, so the watcher's reconnect can't change the state first.
    // SAFETY: the loop is live, and this thread doesn't hold its lock.
    unsafe { (shared.api.thread_loop_lock)(shared.thread_loop) };
    // SAFETY: as PipeWire calls it.
    unsafe { changed(data, STATE_PAUSED, STATE_UNCONNECTED, c"gone".as_ptr()) };
    let state = shared.state.load(Ordering::Acquire);
    // SAFETY: locked above.
    unsafe { (shared.api.thread_loop_unlock)(shared.thread_loop) };

    assert_eq!(state, STATE_ERROR);
}

/// As `a_loss_right_after_a_reconnect_is_reconnected_too`, after a time away.
#[test]
fn a_loss_right_after_coming_back_is_reconnected_too() {
    let (_mic, script, connects) = microphone(3, 0);
    go_away(&script, 2);

    come_back(&script, &connects);

    assert_eq!(connects.recv_timeout(LONG), Ok(4));
}
