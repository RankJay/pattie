//! Closing a Device while its watcher waits for a PipeWire that doesn't answer: its
//! socket takes the connection, and nothing comes back.

use super::*;

/// Well under the 2 s `connect` waits for an answer, and long for a close.
const SOON: Duration = Duration::from_secs(1);

/// PipeWire comes back, takes the Device's connection and never answers.
fn come_back_silent(script: &Script, connects: &Receiver<u32>) {
    script.silent.store(true, Ordering::Release);
    script.lose();
    assert_eq!(connects.recv_timeout(LONG), Ok(2));
}

fn time_to_close(mic: Device) -> Duration {
    let closing = std::time::Instant::now();
    drop(mic);
    closing.elapsed()
}

#[test]
fn closing_ends_the_wait_for_a_pipewire_that_does_not_answer() {
    let (mic, script, connects) = microphone(0, 0);
    come_back_silent(&script, &connects);
    while script.waits.load(Ordering::Acquire) == 0 {
        std::thread::yield_now();
    }

    let took = time_to_close(mic);

    assert!(took < SOON, "closing took {took:?}");
}

/// The close comes after the watcher looked for one and before it waits: a wake-up sent
/// at that moment without the loop's lock would reach nobody.
#[test]
fn closing_just_before_the_wait_starts_ends_it_too() {
    let (mic, script, connects) = microphone(0, 0);
    script.wait_after_close.store(true, Ordering::Release);
    come_back_silent(&script, &connects);

    let took = time_to_close(mic);

    assert!(took < SOON, "closing took {took:?}");
}
