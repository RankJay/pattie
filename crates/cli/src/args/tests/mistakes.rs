//! What each mistake on the command line is told: which word, and what is accepted.

use super::super::*;

fn error(args: &[&str]) -> String {
    parse(args).unwrap_err()
}

#[test]
fn nothing_typed_shows_every_command() {
    let error = error(&[]);
    assert!(
        error.starts_with("usage:\n  pattie-cli mic <name>"),
        "{error}"
    );
    assert!(
        error.ends_with("`pattie-cli help` explains them"),
        "{error}"
    );
}

#[test]
fn an_unknown_command_is_named_with_the_ones_there_are() {
    for word in ["mick", "Mic", "--rate"] {
        assert_eq!(
            error(&[word, "Agent Mic"]),
            format!(
                "there is no command `{word}`: use mic, speaker, measure, install or uninstall \
                 (`pattie-cli help` explains them)"
            )
        );
    }
}

#[test]
fn measure_names_everything_it_measures() {
    let expected = "measure needs `mic`, `speaker`, `frames`, `drift` or `cable`";
    assert_eq!(error(&["measure"]), expected);
    assert_eq!(error(&["measure", "loopback", "X"]), expected);
}

#[test]
fn an_option_a_command_lacks_is_named_with_the_ones_it_has() {
    assert_eq!(
        error(&["mic", "M", "--ton", "440"]),
        "mic has no option `--ton`; it takes --tone, --rate, --channels"
    );
    assert_eq!(
        error(&["speaker", "S", "--tone=440"]),
        "speaker has no option `--tone`; it takes --rate, --channels"
    );
    assert_eq!(
        error(&["measure", "drift", "M", "--rate", "48000"]),
        "measure drift has no option `--rate`; it takes --seconds, --ppm, --uncorrected"
    );
    assert_eq!(
        error(&["uninstall", "--now"]),
        "uninstall has no option `--now`; it takes none"
    );
}

#[test]
fn an_option_without_its_value_is_told_what_it_needs() {
    let cases: [(&[&str], &str); 5] = [
        (
            &["mic", "M", "--rate"],
            "--rate needs 44100, 48000 or 96000",
        ),
        (&["mic", "M", "--channels"], "--channels needs 1 to 8"),
        (&["mic", "M", "--tone"], "--tone needs a frequency in Hz"),
        (
            &["measure", "mic", "M", "--seconds"],
            "--seconds needs a whole number from 1 to 86400",
        ),
        (
            &["measure", "drift", "M", "--ppm"],
            "--ppm needs a drift from -1000 to 1000",
        ),
    ];
    for (args, expected) in cases {
        assert_eq!(error(args), expected, "{args:?}");
    }
    assert_eq!(
        error(&["measure", "drift", "M", "--uncorrected=no"]),
        "--uncorrected takes no value"
    );
}

#[test]
fn a_missing_name_is_asked_for_with_the_commands_usage() {
    assert_eq!(
        error(&["mic", "--tone", "440"]),
        "mic needs <name>\n\
         usage: pattie-cli mic <name> [--tone <hz>] [--rate <hz>] [--channels <n>]"
    );
    assert_eq!(
        error(&["measure", "cable", "In"]),
        "measure cable needs <render endpoint> <capture endpoint>\n\
         usage: pattie-cli measure cable <render endpoint> <capture endpoint> [--seconds <n>]"
    );
    assert!(error(&["install"]).starts_with("install needs <package folder or pattie.inf>\n"));
}

#[test]
fn a_word_too_many_is_named_and_a_name_with_spaces_gets_quotes() {
    assert_eq!(
        error(&["mic", "Agent", "Mic"]),
        "mic doesn't expect `Mic`; a name with spaces needs quotes\n\
         usage: pattie-cli mic <name> [--tone <hz>] [--rate <hz>] [--channels <n>]"
    );
    assert_eq!(
        error(&["uninstall", "now"]),
        "uninstall doesn't expect `now`\nusage: pattie-cli uninstall"
    );
}
