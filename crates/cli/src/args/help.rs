//! Every command and option by name, and what the help says about each. The
//! parser reads the same tables, so the help can't promise something else.

use std::fmt::Write;

pub(super) struct Topic {
    /// The words that ask for it. Several share a topic when they take the same
    /// operands and options.
    pub names: &'static [&'static str],
    /// `names` as the usage line shows them.
    title: &'static str,
    pub operands: &'static [&'static str],
    pub options: &'static [Opt],
    about: &'static str,
}

#[derive(Clone, Copy)]
pub(super) struct Opt {
    pub name: &'static str,
    /// What follows it, or empty for an option that takes no value.
    pub value: &'static str,
    about: &'static str,
}

const fn opt(name: &'static str, value: &'static str, about: &'static str) -> Opt {
    Opt { name, value, about }
}

const TONE: Opt = opt(
    "--tone",
    "<hz>",
    "pitch, below half the rate; 440 if not given",
);
const RATE: Opt = opt(
    "--rate",
    "<hz>",
    "44100, 48000 or 96000; 48000 if not given",
);
const CHANNELS: Opt = opt("--channels", "<n>", "1 to 8; 1 if not given");
const SECONDS: Opt = opt(
    "--seconds",
    "<n>",
    "how long, 1 to 86400; 60 if not given (drift: 3600)",
);
const PPM: Opt = opt(
    "--ppm",
    "<p>",
    "how far the source's clock is off, -1000 to 1000 ppm; 50 if not given",
);
const UNCORRECTED: Opt = opt("--uncorrected", "", "turns drift correction off");
const OPTIONS: [Opt; 6] = [TONE, RATE, CHANNELS, SECONDS, PPM, UNCORRECTED];

pub(super) const TOPICS: [Topic; 7] = [
    Topic {
        names: &["mic"],
        title: "mic",
        operands: &["<name>"],
        options: &[TONE, RATE, CHANNELS],
        about: "Adds a microphone that plays a tone, until you press Enter or stdin ends.",
    },
    Topic {
        names: &["speaker"],
        title: "speaker",
        operands: &["<name>"],
        options: &[RATE, CHANNELS],
        about: "Adds a speaker and shows how loud apps play to it, until Enter or stdin ends.",
    },
    Topic {
        names: &["measure mic", "measure speaker", "measure frames"],
        title: "measure mic|speaker|frames",
        operands: &["<name>"],
        options: &[SECONDS, RATE, CHANNELS],
        about: "Windows: latency and glitches through WASAPI, as a meeting app sees them.",
    },
    Topic {
        names: &["measure drift"],
        title: "measure drift",
        operands: &["<name>"],
        options: &[SECONDS, PPM, UNCORRECTED],
        about: "Windows: a live source whose clock is off; its latency every 10 s, as CSV.",
    },
    Topic {
        names: &["measure cable"],
        title: "measure cable",
        operands: &["<render endpoint>", "<capture endpoint>"],
        options: &[SECONDS],
        about: "Windows: latency from one endpoint to another, each named by part of its name.",
    },
    Topic {
        names: &["install"],
        title: "install",
        operands: &["<package folder or pattie.inf>"],
        options: &[],
        about: "Windows, as administrator: installs the driver. Safe to repeat.",
    },
    Topic {
        names: &["uninstall"],
        title: "uninstall",
        operands: &[],
        options: &[],
        about: "Windows, as administrator: removes the driver and its devices.",
    },
];

impl Topic {
    /// `pattie-cli mic <name> [--tone <hz>] ...`
    pub fn usage(&self) -> String {
        let mut line = format!("pattie-cli {}", self.title);
        for operand in self.operands {
            let _ = write!(line, " {operand}");
        }
        for option in self.options {
            let _ = write!(line, " [{}]", option.typed());
        }
        line
    }
}

impl Opt {
    fn typed(&self) -> String {
        format!("{} {}", self.name, self.value)
            .trim_end()
            .to_string()
    }
}

/// Every command, one line each.
pub fn usage() -> String {
    let lines = TOPICS.iter().map(|topic| format!("\n  {}", topic.usage()));
    format!("usage:{}", lines.collect::<String>())
}

/// The whole help.
pub fn all() -> String {
    let mut text = format!(
        "{}: adds a virtual microphone or speaker to this PC, to try Pattie out\n\nusage:\n",
        version()
    );
    for topic in &TOPICS {
        let _ = writeln!(text, "  {}\n      {}", topic.usage(), topic.about);
    }
    let _ = writeln!(text, "\noptions:{}", options(&OPTIONS));
    text += "\nA name with spaces needs quotes. A bare -- ends the options.\n\
             Exit codes: 0 done, 1 failed, 2 a mistake on the command line,\n\
             3010 (install, uninstall) done once Windows restarts.\n\
             On Windows, a microphone or speaker needs the driver installed first.\n\
             More: https://github.com/RankJay/pattie";
    text
}

/// The help for the commands `asked` names ("mic", "measure"); None if there are none.
pub fn about(asked: &str) -> Option<String> {
    let group = format!("{asked} ");
    let named = |name: &&str| *name == asked || name.starts_with(&group);
    let found: Vec<String> = TOPICS
        .iter()
        .filter(|topic| topic.names.iter().any(named))
        .map(|topic| {
            let options = options(topic.options);
            format!("usage: {}\n  {}{options}", topic.usage(), topic.about)
        })
        .collect();
    (!found.is_empty()).then(|| found.join("\n\n"))
}

fn options(options: &[Opt]) -> String {
    let line = |option: &Opt| format!("\n  {:<15} {}", option.typed(), option.about);
    options.iter().map(line).collect()
}

pub fn version() -> String {
    format!("pattie-cli {}", env!("CARGO_PKG_VERSION"))
}
