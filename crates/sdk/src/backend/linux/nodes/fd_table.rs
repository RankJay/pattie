//! Growing this process's table of open files before the Devices outgrow it.
//!
//! Linux doubles the table each time a file doesn't fit: at 64, 128, 256 and 512 open
//! files. In a process with more than one thread, whatever opened that file waits until
//! every CPU has let go of the old table (an RCU grace period): 10 to 50 ms (WSL,
//! 2026-12-25). A Device opens 18 files, so the 4th, 7th and 15th create waited.

use std::fs::File;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::sync::atomic::{AtomicU32, Ordering};

/// The files the smallest table holds.
const SMALLEST_TABLE: i32 = 64;
/// The files a Device opens.
const FILES_PER_DEVICE: i32 = 18;

/// The table is left alone until this many files are open. In the smallest table that
/// leaves room for the Device being created and the next one. An app with one or two
/// Devices and few files of its own never gets here.
const GROW_FROM: i32 = SMALLEST_TABLE - 2 * FILES_PER_DEVICE;

/// The highest file number asked for: a table of 1,024, enough for 50 Devices.
const HIGHEST: i32 = 1_023;

/// Grows the table to 1,024 files in one step, on a thread of its own, once per
/// process, when a Device about to be created finds it filling up. The app's limit on
/// open files stays as it is, and nothing stays open. A create that needs a bigger
/// table before this is done waits for the rest of it, not for a step of its own. Any
/// failure is ignored: the table then grows as it always did.
pub(super) fn grow_ahead() {
    // The process that asked: a forked child has a table of its own.
    static ASKED_BY: AtomicU32 = AtomicU32::new(0);
    let process = std::process::id();
    if ASKED_BY.load(Ordering::Relaxed) == process {
        return;
    }
    // A new file gets the lowest free number: how full the table is.
    let Ok(file) = File::open("/dev/null") else {
        return;
    };
    if file.as_raw_fd() < GROW_FROM || ASKED_BY.swap(process, Ordering::Relaxed) == process {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("pattie-fd-table".into())
        .spawn(move || grow(&file));
}

/// Makes the table hold file number `HIGHEST`, or the highest the process's limit
/// allows: puts a copy of `file` there, and closes it.
fn grow(file: &File) {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `limit` is live and the kernel fills it in.
    if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &raw mut limit) } != 0 {
        return;
    }
    let allowed = i32::try_from(limit.rlim_cur).unwrap_or(i32::MAX);
    let highest = HIGHEST.min(allowed - 1);
    if highest < SMALLEST_TABLE {
        return;
    }
    // SAFETY: no pointers; copies an open descriptor to the lowest free number from
    // `highest` up, or returns -1.
    let copy = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_DUPFD_CLOEXEC, highest) };
    if copy >= 0 {
        // SAFETY: a fresh descriptor nothing else owns.
        drop(unsafe { OwnedFd::from_raw_fd(copy) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// How many files the table holds: the kernel's own count.
    fn table_size() -> u32 {
        let status = std::fs::read_to_string("/proc/self/status").unwrap();
        let size = status.lines().find_map(|line| line.strip_prefix("FDSize:"));
        size.unwrap().trim().parse().unwrap()
    }

    fn count(directory: &str) -> usize {
        std::fs::read_dir(directory).unwrap().count()
    }

    /// `grow_ahead`, until its thread (if it made one) has ended: the table's size.
    fn grown() -> u32 {
        let threads = count("/proc/self/task");
        grow_ahead();
        let since = Instant::now();
        while count("/proc/self/task") > threads {
            assert!(since.elapsed() < Duration::from_secs(10), "still growing");
            std::thread::yield_now();
        }
        table_size()
    }

    #[test]
    fn the_table_grows_once_it_fills_up_as_far_as_the_limit_allows() {
        for (limit, expected) in [
            (1_024, 1_024),
            (1_000, 1_024),
            (256, 256),
            (100, 128),
            (60, 64),
        ] {
            let child = std::process::Command::new("sh")
                .args(["-c", "ulimit -Sn $0 && exec \"$@\"", &limit.to_string()])
                .arg(std::env::current_exe().unwrap())
                .args(["--ignored", "--nocapture", "--exact"])
                .arg("backend::linux::nodes::fd_table::tests::in_a_process_of_its_own")
                .env("GROWS_TO", expected.to_string())
                .output()
                .unwrap();

            let printed = String::from_utf8_lossy(&child.stdout);
            assert!(child.status.success(), "limit {limit}: {printed}");
            assert!(printed.contains("1 passed"), "limit {limit}: {printed}");
        }
    }

    #[test]
    #[ignore = "run by the test above: the table and the limit are the whole process's"]
    fn in_a_process_of_its_own() {
        let expected: u32 = std::env::var("GROWS_TO").unwrap().parse().unwrap();
        // More than 64 when the tests beside the one above had more files open.
        let before = table_size();
        assert_eq!(grown(), before, "roomy");

        let _files: Vec<File> = (0..GROW_FROM)
            .map(|_| File::open("/dev/null").unwrap())
            .collect();
        let open = count("/proc/self/fd");

        assert_eq!(grown(), expected.max(before), "filling up");
        assert_eq!(count("/proc/self/fd"), open, "left open");
    }
}
