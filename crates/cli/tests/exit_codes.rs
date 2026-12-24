//! What a script sees of the built program: exit codes, which stream the text is
//! on, and a pipe whose reader has gone. Nothing here creates a Device.

use std::process::{Command, Output, Stdio};

fn pattie_cli(args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_pattie-cli"));
    command.args(args).stdin(Stdio::null());
    command
}

/// The exit code, stdout and stderr.
fn seen(output: Output) -> (Option<i32>, String, String) {
    let text = |bytes| String::from_utf8(bytes).unwrap();
    (
        output.status.code(),
        text(output.stdout),
        text(output.stderr),
    )
}

#[test]
fn help_is_output_and_succeeds() {
    let (code, out, err) = seen(pattie_cli(&["mic", "--help"]).output().unwrap());
    assert_eq!((code, err.as_str()), (Some(0), ""));
    assert!(out.starts_with("usage: pattie-cli mic <name>"), "{out}");
}

#[test]
fn a_mistake_is_an_error_with_a_code_of_its_own() {
    for args in [&[][..], &["mick"], &["mic", "A", "--rate", "47000"]] {
        let (code, out, err) = seen(pattie_cli(args).output().unwrap());
        assert_eq!((code, out.as_str()), (Some(2), ""), "{args:?}");
        assert!(!err.is_empty(), "{args:?}");
    }
}

#[test]
fn a_reader_who_left_is_no_panic() {
    let (reader, stdout) = std::io::pipe().unwrap();
    drop(reader);
    let (code, _, err) = seen(pattie_cli(&["help"]).stdout(stdout).output().unwrap());
    assert_eq!((code, err.as_str()), (Some(0), ""));
}

/// A lone surrogate, which Windows allows in a file name and an argument.
#[cfg(windows)]
#[test]
fn an_argument_that_isnt_unicode_is_a_mistake_not_a_panic() {
    use std::os::windows::ffi::OsStringExt;
    let name = std::ffi::OsString::from_wide(&[0xD800]);
    let (code, _, err) = seen(pattie_cli(&["mic"]).arg(name).output().unwrap());
    assert_eq!(code, Some(2), "{err}");
    assert!(err.contains("isn't valid Unicode"), "{err}");
}
