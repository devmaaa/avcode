//! Command-line entry point for the staged Codex diagnostic.

use std::ffi::OsString;
use std::io::{self, Write as _};
use std::path::PathBuf;
use std::time::Duration;

use avcode_engine::codex_diagnostic::{Diagnostic, OneTurn, Stage};

pub(crate) const COMMAND: &str = "codex-diagnostic";
const USAGE: &str = "Usage: avcode codex-diagnostic [describe|check|handshake|one-turn] --binary PATH --data-dir PATH --codex-home PATH\nOne-turn requires --prompt TEXT --model ID --reasoning LEVEL. Optional: --deadline-seconds N (default 30), --acknowledge-uncertain.";

pub(crate) fn run(args: impl IntoIterator<Item = OsString>) {
    if let Err(error) = report(args) {
        let _ = writeln!(io::stderr().lock(), "{error}");
        std::process::exit(1);
    }
}

fn report(args: impl IntoIterator<Item = OsString>) -> Result<(), String> {
    let (diagnostic, stage) = parse(args).map_err(|error| format!("{error}\n{USAGE}"))?;
    let report = diagnostic.run(stage).map_err(|error| error.to_string())?;
    writeln!(io::stdout().lock(), "{report}").map_err(|error| error.to_string())
}

fn parse(args: impl IntoIterator<Item = OsString>) -> Result<(Diagnostic, Stage), &'static str> {
    let mut args = args.into_iter().peekable();
    let stage = match args.peek().and_then(|argument| argument.to_str()) {
        Some(name @ ("describe" | "check" | "handshake" | "one-turn")) => {
            let name = name.to_owned();
            args.next();
            name
        }
        Some(flag) if flag.starts_with("--") => "describe".into(),
        _ => return Err("Choose a Codex diagnostic stage."),
    };
    let one_turn = stage == "one-turn";
    let mut options = Options::default();
    while let Some(flag) = args.next() {
        if flag == "--acknowledge-uncertain" && one_turn && !options.acknowledge_uncertain {
            options.acknowledge_uncertain = true;
            continue;
        }
        let slot = match flag.to_str() {
            Some("--binary") => &mut options.binary,
            Some("--data-dir") => &mut options.data,
            Some("--codex-home") => &mut options.profile,
            Some("--prompt") if one_turn => &mut options.prompt,
            Some("--model") if one_turn => &mut options.model,
            Some("--reasoning") if one_turn => &mut options.reasoning,
            Some("--deadline-seconds") if one_turn => &mut options.seconds,
            _ => return Err("An option is unknown or cannot be used in this stage."),
        };
        if slot.is_some() {
            return Err("Each diagnostic option may be supplied once.");
        }
        *slot = Some(args.next().ok_or("A diagnostic option needs a value.")?);
    }
    options.into_request(&stage)
}

#[derive(Default)]
struct Options {
    binary: Option<OsString>,
    data: Option<OsString>,
    profile: Option<OsString>,
    prompt: Option<OsString>,
    model: Option<OsString>,
    reasoning: Option<OsString>,
    seconds: Option<OsString>,
    acknowledge_uncertain: bool,
}

impl Options {
    fn into_request(self, stage: &str) -> Result<(Diagnostic, Stage), &'static str> {
        let request = Diagnostic {
            executable: PathBuf::from(self.binary.ok_or("Supply --binary.")?),
            data_dir: PathBuf::from(self.data.ok_or("Supply --data-dir.")?),
            codex_home: PathBuf::from(self.profile.ok_or("Supply --codex-home.")?),
        };
        let stage = match stage {
            "check" => Stage::Check,
            "handshake" => Stage::Handshake,
            "one-turn" => {
                let seconds = match self.seconds {
                    Some(value) => value
                        .to_str()
                        .and_then(|value| value.parse::<u64>().ok())
                        .ok_or("--deadline-seconds needs a whole number.")?,
                    None => 30,
                };
                Stage::OneTurn(OneTurn {
                    prompt: required_text(self.prompt, "Supply one UTF-8 --prompt.")?,
                    model: required_text(self.model, "Supply --model.")?,
                    reasoning_level: required_text(self.reasoning, "Supply --reasoning.")?,
                    deadline: Duration::from_secs(seconds),
                    acknowledge_uncertain: self.acknowledge_uncertain,
                })
            }
            _ => Stage::Describe,
        };
        Ok((request, stage))
    }
}

fn required_text(value: Option<OsString>, error: &'static str) -> Result<String, &'static str> {
    value
        .and_then(|value| value.into_string().ok())
        .ok_or(error)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(stage: &[&str], extras: &[&str]) -> Result<(Diagnostic, Stage), &'static str> {
        parse(
            stage
                .iter()
                .chain(&[
                    "--binary",
                    "/stand-in",
                    "--data-dir",
                    "/data",
                    "--codex-home",
                    "/profile",
                ])
                .chain(extras)
                .map(OsString::from),
        )
    }

    #[test]
    fn only_a_named_one_turn_can_take_a_prompt() {
        assert!(matches!(read(&[], &[]), Ok((_, Stage::Describe))));
        for stage in [
            &[][..],
            &["describe"],
            &["check"],
            &["handshake"],
            &["one-typo"],
        ] {
            assert!(read(stage, &["--prompt", "example"]).is_err());
        }
        assert!(matches!(
            read(
                &["one-turn"],
                &[
                    "--prompt",
                    "example",
                    "--model",
                    "synthetic",
                    "--reasoning",
                    "low"
                ]
            ),
            Ok((_, Stage::OneTurn(_)))
        ));
        assert!(
            read(
                &["one-turn"],
                &["--prompt", "example", "--prompt", "second"]
            )
            .is_err()
        );
    }
}
