//! pattie-cli: create a Pattie Device from the command line, for testing the
//! driver (first VM test, see driver/README.md).
//!
//! ```text
//! pattie-cli mic <name> [--tone <hz>] [--rate <hz>] [--channels <n>]
//! pattie-cli speaker <name> [--rate <hz>] [--channels <n>]
//! pattie-cli measure mic|speaker|frames <name> [--seconds <n>] [--rate <hz>] [--channels <n>]
//! pattie-cli measure drift <name> [--seconds <n>] [--ppm <p>] [--uncorrected]
//! pattie-cli measure cable <render endpoint> <capture endpoint> [--seconds <n>]
//! pattie-cli install <package folder or pattie.inf>      (as administrator)
//! pattie-cli uninstall                                   (as administrator)
//! ```
//!
//! Exit codes: 0 done, 1 failed, 2 a mistake on the command line (nothing ran), and
//! from install and uninstall 3010 when Windows finishes at the next restart (an app
//! holds a Device: ADR 0024).
//!
//! Press Enter to stop: the Device is dropped and its endpoint should disappear.
//! `pattie-cli help` (args/help.rs) says what each command and option does.

use std::process::ExitCode;

mod args;
#[cfg_attr(not(windows), allow(dead_code))] // used by `measure`, which is Windows-only
mod clicks;
mod commands;
mod create_error;
#[cfg_attr(not(windows), allow(dead_code))] // used by `measure frames`, which is Windows-only
mod frame_check;
mod gap_meter;
mod health;
mod pick_endpoint;
mod say;

use args::{Command, DeviceFormat};
use say::{complain, say};

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let mut words = Vec::new();
    for arg in &args {
        let Some(word) = arg.to_str() else {
            return fail(WRONG_USAGE, &format!("{arg:?} isn't valid Unicode"));
        };
        words.push(word);
    }
    let command = match args::parse(&words) {
        Ok(command) => command,
        Err(mistake) => return fail(WRONG_USAGE, &mistake),
    };
    match run(command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => fail(ExitCode::FAILURE, &message),
    }
}

/// A mistake on the command line: nothing ran. Apart from 1, a command that failed.
const WRONG_USAGE: u8 = 2;

fn fail(code: impl Into<ExitCode>, message: &str) -> ExitCode {
    complain(message);
    code.into()
}

fn run(command: Command) -> Result<(), String> {
    match command {
        Command::Show { text } => {
            say(&text);
            Ok(())
        }
        Command::Mic { name, hz, format } => commands::mic::run_mic(name, hz, format),
        Command::Speaker { name, format } => commands::speaker::run_speaker(name, format),
        Command::Measure {
            direction,
            name,
            seconds,
            format,
        } => run_measure(direction, name, seconds, format),
        Command::Drift {
            name,
            seconds,
            ppm,
            correct,
        } => run_drift(name, seconds, ppm, correct),
        Command::Cable {
            render,
            capture,
            seconds,
        } => run_cable(render, capture, seconds),
        Command::Install { package } => {
            finish_setup(pattie_install::install(package, &mut |line| {
                say(line);
            }))
        }
        Command::Uninstall => finish_setup(pattie_install::uninstall(&mut |line| {
            say(line);
        })),
    }
}

/// Ends an install or uninstall with msiexec's exit codes (ADR 0024): 3010
/// when Windows finishes it at the next restart. `ExitCode` holds only a `u8`,
/// hence `exit`.
fn finish_setup(result: Result<pattie_install::Outcome, String>) -> Result<(), String> {
    let outcome = result?;
    if outcome.reboot_required() {
        #[expect(
            clippy::disallowed_methods,
            reason = "no Device exists on the install path, and ExitCode can't hold 3010"
        )]
        std::process::exit(outcome.exit_code());
    }
    Ok(())
}

#[cfg(windows)]
fn run_measure(
    direction: &str,
    name: &str,
    seconds: u64,
    format: DeviceFormat,
) -> Result<(), String> {
    commands::measure::run(direction, name, seconds, format)
}

#[cfg(not(windows))]
fn run_measure(_: &str, _: &str, _: u64, _: DeviceFormat) -> Result<(), String> {
    Err("measure uses WASAPI and runs on Windows only".to_string())
}

#[cfg(windows)]
fn run_cable(render: &str, capture: &str, seconds: u64) -> Result<(), String> {
    commands::measure::cable(render, capture, seconds)
}

#[cfg(not(windows))]
fn run_cable(_: &str, _: &str, _: u64) -> Result<(), String> {
    Err("measure uses WASAPI and runs on Windows only".to_string())
}

#[cfg(windows)]
fn run_drift(name: &str, seconds: u64, ppm: f64, correct: bool) -> Result<(), String> {
    commands::measure::drift(name, seconds, ppm, correct)
}

#[cfg(not(windows))]
fn run_drift(_: &str, _: u64, _: f64, _: bool) -> Result<(), String> {
    Err("measure uses WASAPI and runs on Windows only".to_string())
}
