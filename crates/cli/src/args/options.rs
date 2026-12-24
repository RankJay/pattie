//! What follows a command: its operands and its options, in any order.

use super::DeviceFormat;
use super::help::Topic;
use std::str::FromStr;

#[derive(Default)]
pub(super) struct Given<'a> {
    pub operands: Vec<&'a str>,
    pub format: DeviceFormat,
    pub seconds: Option<u64>,
    pub ppm: Option<f64>,
    pub uncorrected: bool,
    tone: Option<&'a str>,
}

/// Reads `args` by `topic`'s options; None when they ask for its help.
pub(super) fn read<'a>(
    topic: &Topic,
    called: &str,
    args: &[&'a str],
) -> Result<Option<Given<'a>>, String> {
    let mut given = Given::default();
    let mut args = args.iter().copied();
    while let Some(arg) = args.next() {
        if matches!(arg, "--help" | "-h") {
            return Ok(None);
        }
        if arg == "--" {
            given.operands.extend(args);
            break;
        }
        if !arg.starts_with("--") {
            given.operands.push(arg);
            continue;
        }
        let (name, joined) = match arg.split_once('=') {
            Some((name, value)) => (name, Some(value)),
            None => (arg, None),
        };
        let Some(option) = topic.options.iter().find(|option| option.name == name) else {
            let names: Vec<&str> = topic.options.iter().map(|option| option.name).collect();
            let takes = match names[..] {
                [] => "none".to_string(),
                _ => names.join(", "),
            };
            return Err(format!("{called} has no option `{name}`; it takes {takes}"));
        };
        if !option.value.is_empty() {
            given.set(name, joined.or_else(|| args.next()))?;
        } else if joined.is_some() {
            return Err(format!("{name} takes no value"));
        } else {
            given.uncorrected = true;
        }
    }
    Ok(Some(given))
}

impl<'a> Given<'a> {
    /// Sets option `name`; `value` is None when nothing followed it.
    fn set(&mut self, name: &str, value: Option<&'a str>) -> Result<(), String> {
        match name {
            "--rate" => {
                self.format.rate = number(value)
                    .filter(|rate| matches!(rate, 44_100 | 48_000 | 96_000))
                    .ok_or("--rate needs 44100, 48000 or 96000")?;
            }
            "--channels" => {
                self.format.channels = number(value)
                    .filter(|channels| (1..=8).contains(channels))
                    .ok_or("--channels needs 1 to 8")?;
            }
            "--seconds" => {
                let seconds = number(value).filter(|seconds| (1..=86_400).contains(seconds));
                self.seconds =
                    Some(seconds.ok_or("--seconds needs a whole number from 1 to 86400")?);
            }
            "--ppm" => {
                let ppm = number(value).filter(|ppm: &f64| ppm.abs() <= 1_000.0);
                self.ppm = Some(ppm.ok_or("--ppm needs a drift from -1000 to 1000")?);
            }
            _ => self.tone = Some(value.ok_or("--tone needs a frequency in Hz")?),
        }
        Ok(())
    }

    /// `--tone`, 440 Hz by default. Checked last: its limit depends on the rate.
    pub fn tone_hz(&self) -> Result<f32, String> {
        let limit = self.format.rate / 2;
        match self.tone {
            None => Ok(440.0),
            Some(tone) => number(Some(tone))
                .filter(|&hz: &f32| hz > 0.0 && hz < limit as f32)
                .ok_or_else(|| format!("--tone needs a frequency between 0 and {limit} Hz")),
        }
    }
}

fn number<T: FromStr>(value: Option<&str>) -> Option<T> {
    value?.parse().ok()
}
