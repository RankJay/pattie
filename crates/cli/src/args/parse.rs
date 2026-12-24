//! parse(): the command line read into a Command, or what's wrong with it.

use super::Command;
use super::help::{self, TOPICS, Topic};
use super::options::{self, Given};

/// The command `args` (without the program name) ask for, or the message to show.
pub fn parse<'a>(args: &[&'a str]) -> Result<Command<'a>, String> {
    match *args {
        [] => return Err(format!("{}\n\n{EXPLAIN}", help::usage())),
        ["help" | "--help" | "-h" | "/?"] => return Ok(Command::Show { text: help::all() }),
        ["help", ref words @ ..] => return show(&words.join(" ")),
        ["measure", "--help" | "-h", ..] => return show("measure"),
        ["--version" | "-V", ..] => {
            let text = help::version();
            return Ok(Command::Show { text });
        }
        _ => {}
    }
    let (topic, called, rest) = topic_of(args)?;
    let Some(given) = options::read(topic, called, rest)? else {
        return show(called);
    };
    check_count(topic, called, &given.operands)?;
    command(called, &given)
}

/// `called` with its operands counted: the Command, with the defaults filled in.
fn command<'a>(called: &'static str, given: &Given<'a>) -> Result<Command<'a>, String> {
    let format = given.format;
    Ok(match (called, &given.operands[..]) {
        ("mic", &[name]) => Command::Mic {
            name,
            hz: given.tone_hz()?,
            format,
        },
        ("speaker", &[name]) => Command::Speaker { name, format },
        ("measure drift", &[name]) => Command::Drift {
            name,
            seconds: given.seconds.unwrap_or(3_600),
            ppm: given.ppm.unwrap_or(50.0),
            correct: !given.uncorrected,
        },
        ("measure cable", &[render, capture]) => Command::Cable {
            render,
            capture,
            seconds: given.seconds.unwrap_or(60),
        },
        ("install", &[package]) => Command::Install { package },
        ("uninstall", _) => Command::Uninstall,
        (called, names) => Command::Measure {
            direction: called.strip_prefix("measure ").unwrap_or(called),
            name: names[0],
            seconds: given.seconds.unwrap_or(60),
            format,
        },
    })
}

const EXPLAIN: &str = "`pattie-cli help` explains them";

fn show<'a>(asked: &str) -> Result<Command<'a>, String> {
    let text = help::about(asked).ok_or_else(|| no_command(asked))?;
    Ok(Command::Show { text })
}

fn no_command(word: &str) -> String {
    format!(
        "there is no command `{word}`: use mic, speaker, measure, install or uninstall ({EXPLAIN})"
    )
}

/// The topic `args` start with, its name as typed, and the arguments after it.
fn topic_of<'s, 'a>(
    args: &'s [&'a str],
) -> Result<(&'static Topic, &'static str, &'s [&'a str]), String> {
    for topic in &TOPICS {
        for &name in topic.names {
            let words: Vec<&str> = name.split(' ').collect();
            if let Some(rest) = args.strip_prefix(&words[..]) {
                return Ok((topic, name, rest));
            }
        }
    }
    Err(match args[0] {
        "measure" => "measure needs `mic`, `speaker`, `frames`, `drift` or `cable`".to_string(),
        word => no_command(word),
    })
}

/// Exactly the operands `topic` takes; the shell splits a name that isn't quoted.
fn check_count(topic: &Topic, called: &str, operands: &[&str]) -> Result<(), String> {
    let problem = if operands.len() < topic.operands.len() {
        format!("{called} needs {}", topic.operands.join(" "))
    } else if let Some(extra) = operands.get(topic.operands.len()) {
        let quotes = match topic.operands {
            [] => "",
            _ => "; a name with spaces needs quotes",
        };
        format!("{called} doesn't expect `{extra}`{quotes}")
    } else {
        return Ok(());
    };
    Err(format!("{problem}\nusage: {}", topic.usage()))
}
