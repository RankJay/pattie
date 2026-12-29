//! Why PipeWire is out of reach: Flatpak, PulseAudio, another user's session.

use super::*;

const ME: u32 = 1000;
const GREETER: u32 = 120; // gdm's login screen runs its own PulseAudio

fn processes(list: &[(u32, &str)]) -> Vec<(u32, impl FnOnce() -> Option<String>)> {
    list.iter()
        .map(|&(uid, comm)| {
            let name = comm.to_string();
            (uid, move || Some(name))
        })
        .collect()
}

#[test]
fn this_users_pulseaudio_means_apps_cannot_see_pipewire_devices() {
    let running = processes(&[
        (
            ME,
            "pipewire
",
        ),
        (
            ME,
            "pulseaudio
",
        ),
    ]);

    assert!(pulseaudio_serves(running, ME));
}

#[test]
fn another_users_pulseaudio_is_not_this_users_sound_server() {
    let running = processes(&[
        (
            GREETER,
            "pulseaudio
",
        ),
        (
            ME,
            "pipewire
",
        ),
    ]);

    assert!(!pulseaudio_serves(running, ME));
}

#[test]
fn pipewires_own_pulseaudio_server_is_pipewire() {
    let running = processes(&[
        (
            ME,
            "pipewire
",
        ),
        (
            ME,
            "pipewire-pulse
",
        ),
    ]);

    assert!(!pulseaudio_serves(running, ME));
}

#[test]
fn pipewire_out_of_reach_in_a_flatpak_names_the_missing_permission() {
    assert_eq!(
        explain(Error::AudioServerUnavailable, true),
        Error::FlatpakNeedsPipeWire
    );
}

#[test]
fn outside_a_flatpak_pipewire_out_of_reach_stays_as_it_is() {
    assert_eq!(
        explain(Error::AudioServerUnavailable, false),
        Error::AudioServerUnavailable
    );
}

#[test]
fn other_errors_in_a_flatpak_stay_as_they_are() {
    assert_eq!(explain(Error::DuplicateName, true), Error::DuplicateName);
}

#[test]
fn the_process_list_includes_this_process_as_this_user() {
    let me = std::fs::read_to_string("/proc/self/comm").unwrap();
    let uid = this_user().unwrap();

    assert!(running_processes().any(|(owner, comm)| owner == uid && comm().as_ref() == Some(&me)));
}

#[test]
fn another_users_process_names_are_not_read() {
    let running = [(GREETER, || panic!("read another user's process name"))];

    assert!(!pulseaudio_serves(running, ME));
}

/// A runtime folder of its own, with a pid file holding `written`.
fn with_pid_file<T>(name: &str, written: &str, run: impl FnOnce(&Path) -> T) -> T {
    let dir = std::env::temp_dir().join(format!("pattie-{name}-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("pulse")).unwrap();
    std::fs::write(dir.join("pulse/pid"), written).unwrap();
    let result = run(&dir);
    std::fs::remove_dir_all(&dir).unwrap();
    result
}

#[test]
fn the_pid_file_names_a_process_that_still_runs() {
    let named = |written: &str| {
        with_pid_file("pid-file", written, |dir| {
            in_pid_file(dir).map(|(owner, name)| (owner, name()))
        })
    };
    let me = std::fs::read_to_string("/proc/self/comm").unwrap();

    let this_process = named(&format!("{}\n", std::process::id()));

    assert_eq!(this_process, Some((this_user().unwrap(), Some(me))));
    // Left behind by a crash (no such process), being written, and not an ID.
    assert_eq!(
        ["4294967295\n", "", "self\n"].map(named),
        [const { None }; 3]
    );
    // Only the start is read: another user's file could go on for ever.
    let endless = format!("{}{}x", std::process::id(), "\n".repeat(40));
    assert!(named(&endless).is_some());
    assert!(in_pid_file(Path::new("/nonexistent")).is_none(), "no file");
}

#[test]
fn a_pid_file_nobody_writes_to_doesnt_hold_up_a_create() {
    with_pid_file("fifo", "", |dir| {
        let fifo = dir.join("pulse/pid");
        std::fs::remove_file(&fifo).unwrap();
        let made = std::process::Command::new("mkfifo").arg(&fifo).status();
        assert!(made.unwrap().success());
        let (done, opened) = std::sync::mpsc::channel();
        let dir = dir.to_owned();
        std::thread::spawn(move || done.send(in_pid_file(&dir).is_none()));

        let read = opened.recv_timeout(std::time::Duration::from_secs(5));

        assert_eq!(read, Ok(true));
    });
}

#[test]
fn pulseaudio_that_starts_is_noticed_at_once_and_a_search_is_shared() {
    use std::io::Write;
    let uid = this_user().unwrap();
    let (check, now) = (PulseAudioCheck::new(), Instant::now());
    let mut searches = 0;
    let mut in_use = |dir: &Path| {
        pulseaudio_in_use(&check, dir, uid, now, || {
            searches += 1;
            false
        })
    };
    assert!(!in_use(Path::new("/nonexistent")));
    // A process that calls itself `pulseaudio` until its input ends.
    let mut pulseaudio = std::process::Command::new("sh")
        .args(["-c", "printf pulseaudio > /proc/$$/comm; echo; read -r _"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut renamed = [0];
    pulseaudio
        .stdout
        .take()
        .unwrap()
        .read_exact(&mut renamed)
        .unwrap();

    let written = pulseaudio.id().to_string();
    let noticed = with_pid_file("started", &written, &mut in_use);

    pulseaudio.stdin.take().unwrap().write_all(b"\n").unwrap();
    pulseaudio.wait().unwrap();
    assert!(noticed);
    assert!(!in_use(Path::new("/nonexistent")));
    assert_eq!(searches, 1);
}
