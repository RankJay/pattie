//! help and --version, and that no Device is ever named "--help".

use super::super::*;

fn shown(args: &[&str]) -> String {
    match parse(args) {
        Ok(Command::Show { text }) => text,
        other => panic!("{args:?} gave {other:?}"),
    }
}

#[test]
fn help_lists_every_command_and_option_and_the_exit_codes() {
    let help = shown(&["help"]);
    for args in [["--help"], ["-h"], ["/?"]] {
        assert_eq!(shown(&args), help);
    }
    for word in [
        "pattie-cli mic <name>",
        "pattie-cli speaker <name>",
        "pattie-cli measure mic|speaker|frames <name>",
        "pattie-cli measure drift <name>",
        "pattie-cli measure cable <render endpoint> <capture endpoint>",
        "pattie-cli install <package folder or pattie.inf>",
        "pattie-cli uninstall",
        "--tone",
        "--rate",
        "--channels",
        "--seconds",
        "--ppm",
        "--uncorrected",
        "3010",
    ] {
        assert!(help.contains(word), "no {word} in:\n{help}");
    }
    assert!(help.lines().all(|line| line.len() <= 100), "{help}");
}

#[test]
fn help_for_one_command_shows_its_own_options_only() {
    let mic = shown(&["help", "mic"]);
    assert!(mic.starts_with("usage: pattie-cli mic <name>"), "{mic}");
    assert!(
        mic.contains("--tone") && !mic.contains("--seconds"),
        "{mic}"
    );
    let asked: [&[&str]; 4] = [
        &["mic", "--help"],
        &["mic", "-h"],
        &["mic", "A", "--help"],
        &["mic", "--tone", "440", "--help"],
    ];
    for args in asked {
        assert_eq!(shown(args), mic, "{args:?}");
    }
    assert_eq!(
        shown(&["measure", "drift", "--help"]),
        shown(&["help", "measure", "drift"])
    );
    assert_eq!(
        shown(&["help", "measure", "speaker"]),
        shown(&["measure", "speaker", "S", "--help"])
    );
}

#[test]
fn help_says_what_an_option_does() {
    let rate = "\n  --rate <hz>     44100, 48000 or 96000; 48000 if not given\n";
    for args in [&["help"][..], &["help", "mic"]] {
        let help = shown(args);
        assert!(help.contains(rate), "{args:?} gave:\n{help}");
    }
}

#[test]
fn help_for_measure_shows_all_it_measures() {
    let measure = shown(&["measure", "--help"]);
    assert_eq!(shown(&["help", "measure"]), measure);
    for word in ["mic|speaker|frames", "measure drift", "measure cable"] {
        assert!(measure.contains(word), "{measure}");
    }
    assert!(!measure.contains("uninstall"), "{measure}");
}

#[test]
fn help_never_installs_or_uninstalls() {
    for args in [
        ["install", "--help"],
        ["uninstall", "--help"],
        ["uninstall", "-h"],
    ] {
        assert!(shown(&args).starts_with("usage: pattie-cli "), "{args:?}");
    }
}

#[test]
fn help_for_a_command_there_isnt_is_a_mistake() {
    let error = parse(&["help", "mick"]).unwrap_err();
    assert!(error.starts_with("there is no command `mick`"), "{error}");
}

#[test]
fn version_is_the_packages() {
    let version = format!("pattie-cli {}", env!("CARGO_PKG_VERSION"));
    assert_eq!(shown(&["--version"]), version);
    assert_eq!(shown(&["-V"]), version);
}
