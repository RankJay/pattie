//! Lets creates skip the search of every process for a second after one found no PulseAudio.

use std::sync::{Mutex, TryLockError};
use std::time::{Duration, Instant};

/// How long a search that found no PulseAudio is trusted. In between, PulseAudio's pid
/// file tells of one that starts. One that writes none, or puts it elsewhere
/// (`PULSE_RUNTIME_PATH`), goes unnoticed until the next search.
const TRUSTED_FOR: Duration = Duration::from_secs(1);

/// The search for PulseAudio, shared by creates close together: it reads all of /proc,
/// 8 to 11 ms among 3,000 processes (WSL, 2026-12-25). Finding it is never remembered.
pub(super) struct PulseAudioCheck {
    /// The user the last search was for and when it began, if it found nothing.
    passed: Mutex<Option<(u32, Instant)>>,
}

impl PulseAudioCheck {
    pub(super) const fn new() -> PulseAudioCheck {
        PulseAudioCheck {
            passed: Mutex::new(None),
        }
    }

    /// Whether PulseAudio runs as `uid` at `now`: what `search` finds, or no if a search
    /// just before found none. It never waits for another create: those made at once
    /// each search. So does a child forked while the lock was held, which nobody there
    /// will unlock.
    pub(super) fn finds(&self, uid: u32, now: Instant, search: impl FnOnce() -> bool) -> bool {
        let trusted = self.with_last(|passed| {
            passed.is_some_and(|(user, at)| {
                user == uid && now.saturating_duration_since(at) < TRUSTED_FOR
            })
        });
        if trusted == Some(true) {
            return false;
        }
        let found = search();
        self.with_last(|passed| *passed = (!found).then_some((uid, now)));
        found
    }

    /// `run` on the last search's answer, unless another thread has it right now.
    fn with_last<T>(&self, run: impl FnOnce(&mut Option<(u32, Instant)>) -> T) -> Option<T> {
        match self.passed.try_lock() {
            Ok(mut passed) => Some(run(&mut passed)),
            Err(TryLockError::Poisoned(poisoned)) => Some(run(&mut poisoned.into_inner())),
            Err(TryLockError::WouldBlock) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: u32 = 1000;
    const ROOT: u32 = 0;

    /// Asks `check` at `now`: whether PulseAudio was found, and whether that took a
    /// search (which finds it if `running`).
    fn ask(check: &PulseAudioCheck, uid: u32, now: Instant, running: bool) -> (bool, bool) {
        let mut searched = false;
        let found = check.finds(uid, now, || {
            searched = true;
            running
        });
        (found, searched)
    }

    #[test]
    fn a_search_that_found_nothing_is_trusted_for_a_second() {
        let check = PulseAudioCheck::new();
        let start = Instant::now();
        let just_before = start + TRUSTED_FOR - Duration::from_millis(1);

        assert_eq!(ask(&check, ME, start, false), (false, true));
        assert_eq!(ask(&check, ME, just_before, true), (false, false));
        // Counted from the search, not from the last create that relied on it.
        assert_eq!(ask(&check, ME, start + TRUSTED_FOR, true), (true, true));
    }

    #[test]
    fn a_refusal_ends_when_pulseaudio_does() {
        let check = PulseAudioCheck::new();
        let now = Instant::now();

        for running in [true, true, false] {
            assert_eq!(ask(&check, ME, now, running), (running, true));
        }
    }

    #[test]
    fn an_answer_is_for_one_user() {
        let check = PulseAudioCheck::new();
        let now = Instant::now();
        ask(&check, ME, now, false);

        assert_eq!(ask(&check, ROOT, now, true), (true, true), "after a setuid");
    }

    #[test]
    fn a_child_forked_while_the_lock_was_held_searches() {
        let check = PulseAudioCheck::new();
        let now = Instant::now();
        ask(&check, ME, now, false);
        // As the child finds it: locked by a thread it doesn't have.
        let _held = check.passed.lock().unwrap();

        assert_eq!(ask(&check, ME, now, true), (true, true));
    }
}
