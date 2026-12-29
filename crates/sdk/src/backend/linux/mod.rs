//! The Linux backend (ADR 0018): the app's own process plays the driver. The
//! In-process core (`backend::in_process`) runs the embedded C core, and each Device
//! becomes a PipeWire node that streams through its Ring ([`nodes`]).

mod nodes;
mod pulseaudio_check;
mod sys;

use crate::Error;
use crate::backend::in_process::InProcessBackend;
use pulseaudio_check::PulseAudioCheck;
use std::io::Read;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

/// PipeWire's graph pulls a whole cycle at once: 1,024 frames (21.3 ms) by
/// default, up to 2,048 at its default maximum. Leading by 960 left every
/// 1,024-frame pull 64 frames short (WSL, 2026-11-08). The most: the lead
/// follows the quantum actually pulled (`Backend::lead_follows_pull`), so a
/// 256-frame graph isn't held 2,048 frames behind.
const LEAD_FRAMES: u32 = 2_048;

/// The default backend on Linux: the process's core and real PipeWire nodes.
/// `PulseAudioInUse` where PulseAudio is this user's sound server: its apps would
/// never see a PipeWire node, so a Device created there would be invisible.
pub(crate) fn backend() -> Result<InProcessBackend, Error> {
    static CHECK: PulseAudioCheck = PulseAudioCheck::new();
    let runtime_dir = std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_default();
    let search = |uid| pulseaudio_serves(running_processes(), uid);
    if this_user().is_some_and(|uid| {
        pulseaudio_in_use(&CHECK, Path::new(&runtime_dir), uid, Instant::now(), || {
            search(uid)
        })
    }) {
        return Err(Error::PulseAudioInUse);
    }
    InProcessBackend::for_process(Arc::new(nodes::PipeWireNodes), LEAD_FRAMES)
}

/// Whether PulseAudio is `uid`'s sound server at `now`. Its pid file, one small file, is
/// read every time; `search` reads every process, so `check` decides how often it runs.
fn pulseaudio_in_use(
    check: &PulseAudioCheck,
    runtime_dir: &Path,
    uid: u32,
    now: Instant,
    search: impl FnOnce() -> bool,
) -> bool {
    pulseaudio_serves(in_pid_file(runtime_dir), uid) || check.finds(uid, now, search)
}

/// What a failure to reach PipeWire means here: in a Flatpak sandbox
/// (`sandboxed`), the one permission the app lacks; anything else, as it is.
fn explain(error: Error, sandboxed: bool) -> Error {
    match error {
        Error::AudioServerUnavailable if sandboxed => Error::FlatpakNeedsPipeWire,
        other => other,
    }
}

/// Whether this process runs in a Flatpak sandbox: Flatpak puts this file at
/// the root of every sandbox it runs.
fn in_flatpak() -> bool {
    std::path::Path::new("/.flatpak-info").exists()
}

/// Whether a `pulseaudio` daemon runs as `uid`: then it is that user's sound
/// server, whether or not PipeWire runs too (Ubuntu 22.04 runs PipeWire for
/// screen sharing and PulseAudio for audio). PipeWire's own PulseAudio server is
/// `pipewire-pulse`, and another user's daemon (the login screen's) serves only
/// that user. `processes` are (owner, name) pairs, names as /proc gives them.
/// Another user's process is passed over without reading its name.
fn pulseaudio_serves<Name: FnOnce() -> Option<String>>(
    processes: impl IntoIterator<Item = (u32, Name)>,
    uid: u32,
) -> bool {
    processes.into_iter().any(|(owner, name)| {
        owner == uid && name().is_some_and(|name| name.trim_end() == "pulseaudio")
    })
}

/// This process's user ID, from /proc (no call into libc).
fn this_user() -> Option<u32> {
    std::fs::metadata("/proc/self").ok().map(|meta| meta.uid())
}

/// Every process this one can see, as (owner, a read of its name). Processes that end
/// while being read are skipped, or have no name.
fn running_processes() -> impl Iterator<Item = (u32, impl FnOnce() -> Option<String>)> {
    std::fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .bytes()
                .all(|b| b.is_ascii_digit())
        })
        .filter_map(|entry| process(&entry.path()))
}

/// The process that PulseAudio's pid file in `runtime_dir` names, if it still runs. A
/// user's sound server writes its own ID there: PulseAudio unless told not to, and
/// `pipewire-pulse`. One file, so every create can read it.
fn in_pid_file(runtime_dir: &Path) -> Option<(u32, impl FnOnce() -> Option<String> + use<>)> {
    // Someone else's folder under sudo: opening a FIFO would wait for good without the
    // flag, and a file can be any size.
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(runtime_dir.join("pulse/pid"));
    let mut written = String::new();
    file.ok()?.take(32).read_to_string(&mut written).ok()?;
    let pid: u32 = written.trim().parse().ok()?;
    process(&Path::new("/proc").join(pid.to_string()))
}

/// The process whose folder in /proc is `folder`, as (owner, a read of its name).
fn process(folder: &Path) -> Option<(u32, impl FnOnce() -> Option<String> + use<>)> {
    let owner = std::fs::metadata(folder).ok()?.uid();
    let comm = folder.join("comm");
    Some((owner, move || std::fs::read_to_string(comm).ok()))
}

#[cfg(test)]
mod tests;
