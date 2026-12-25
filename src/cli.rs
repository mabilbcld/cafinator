use crate::config::AwakeMode;
use crate::duration::parse_duration;
use std::time::Duration;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct CliOptions {
    pub start_active: bool,
    pub duration_override: Option<Option<Duration>>,
    pub mode_override: Option<AwakeMode>,
    pub show_help: bool,
    pub show_version: bool,
}

impl CliOptions {
    pub fn parse<I, S>(args: I) -> Result<Self, String>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut opts = CliOptions::default();
        let mut iter = args.into_iter().skip(1);

        while let Some(arg) = iter.next() {
            match arg.as_ref() {
                "-h" | "--help" => {
                    opts.show_help = true;
                }
                "-V" | "--version" => {
                    opts.show_version = true;
                }
                "-a" | "--start-active" | "--active" => {
                    opts.start_active = true;
                }
                "--indefinite" => {
                    opts.start_active = true;
                    opts.duration_override = Some(None);
                }
                "-m" | "--minutes" => {
                    let val = iter
                        .next()
                        .ok_or_else(|| "Missing value for --minutes".to_string())?;
                    let mins: u64 = val
                        .as_ref()
                        .parse()
                        .map_err(|_| format!("Invalid minutes value: '{}'", val.as_ref()))?;
                    opts.start_active = true;
                    opts.duration_override = Some(if mins == 0 {
                        None
                    } else {
                        Some(Duration::from_secs(mins * 60))
                    });
                }
                "-d" | "--duration" => {
                    let val = iter
                        .next()
                        .ok_or_else(|| "Missing value for --duration".to_string())?;
                    let parsed = parse_duration(val.as_ref())?;
                    opts.start_active = true;
                    opts.duration_override = Some(parsed);
                }
                "--mode" => {
                    let val = iter
                        .next()
                        .ok_or_else(|| "Missing value for --mode".to_string())?;
                    opts.mode_override = Some(match val.as_ref().to_ascii_lowercase().as_str() {
                        "display" => AwakeMode::Display,
                        "system" => AwakeMode::System,
                        other => {
                            return Err(format!(
                                "Invalid mode '{}'. Expected 'display' or 'system'.",
                                other
                            ));
                        }
                    });
                }
                other => {
                    return Err(format!("Unknown argument '{}'. Use --help for usage.", other));
                }
            }
        }

        Ok(opts)
    }

    pub fn help_text() -> &'static str {
        "caffeine-rs - Windows system tray keep-awake utility\n\n\
         USAGE:\n\
         \tcaffeine-rs [OPTIONS]\n\n\
         OPTIONS:\n\
         \t-a, --start-active           Start with keep-awake enabled immediately\n\
         \t-m, --minutes <N>            Start active for N minutes (0 = indefinite)\n\
         \t-d, --duration <DURATION>    Start active for duration (e.g. \"45m\", \"1h 30m\", \"indefinite\")\n\
         \t    --indefinite             Start active indefinitely\n\
         \t    --mode <display|system>  Override awake mode (default: display)\n\
         \t-h, --help                   Show this help message\n\
         \t-V, --version                Show version\n"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cli_flags() {
        let opts = CliOptions::parse([
            "caffeine-rs",
            "--duration",
            "1h 30m",
            "--mode",
            "system",
        ])
        .unwrap();

        assert!(opts.start_active);
        assert_eq!(opts.duration_override, Some(Some(Duration::from_secs(5400))));
        assert_eq!(opts.mode_override, Some(AwakeMode::System));
    }

    #[test]
    fn parses_minutes_zero_as_indefinite() {
        let opts = CliOptions::parse(["caffeine-rs", "-m", "0"]).unwrap();
        assert!(opts.start_active);
        assert_eq!(opts.duration_override, Some(None));
    }

    #[test]
    fn rejects_invalid_mode() {
        assert!(CliOptions::parse(["caffeine-rs", "--mode", "turbo"]).is_err());
    }
}
