//! One file per command the user types; measure, with its sub-commands, is a folder.

use std::sync::{Arc, OnceLock};
use std::thread;

#[cfg(windows)]
pub mod measure;
pub mod mic;
pub mod speaker;

/// Set once the user presses Enter, or stdin ends (closed, or `/dev/null` in a
/// script: that's at once), to what to say about it.
fn stop_on_enter() -> Arc<OnceLock<&'static str>> {
    let stop = Arc::new(OnceLock::new());
    let reason = stop.clone();
    thread::spawn(move || {
        let ended = matches!(std::io::stdin().read_line(&mut String::new()), Ok(0));
        let _ = reason.set(if ended {
            "Stopped, because stdin ended"
        } else {
            "Stopped"
        });
    });
    stop
}
