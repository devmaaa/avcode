//! What the arguments of a plain launch ask for.
//!
//! A mistyped subcommand must not open the app on the person's data, so
//! anything this file does not know is refused.

use std::ffi::OsString;

use avcode_events::{Harness, HarnessSet};

/// Starts real harness discovery instead of the prepared demo.
const HARNESSES: &str = "--harnesses";
const CHECK_HARNESSES_ON_INSTALLED_STARTUP: bool = false;
const INSTALLED_STARTUP_HARNESSES: HarnessSet = HarnessSet::CODEX_ONLY;

fn default_harnesses() -> HarnessSet {
    if CHECK_HARNESSES_ON_INSTALLED_STARTUP
        && cfg!(all(feature = "installed", not(debug_assertions)))
    {
        INSTALLED_STARTUP_HARNESSES
    } else {
        HarnessSet::NONE
    }
}

/// How the window should start.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Launch {
    pub(crate) harnesses: HarnessSet,
}

/// Reads the arguments after the program name.
pub(crate) fn launch(arguments: impl IntoIterator<Item = OsString>) -> Result<Launch, String> {
    let mut requested = None;
    let mut arguments = arguments.into_iter();
    while let Some(argument) = arguments.next() {
        if argument == HARNESSES {
            requested = Some(HarnessSet::ALL);
            continue;
        }
        if let Some(list) = argument
            .to_str()
            .and_then(|arg| arg.strip_prefix("--harnesses="))
        {
            let mut subset = HarnessSet::NONE;
            for key in list.split(',') {
                let harness = Harness::from_key(key)
                    .ok_or_else(|| format!("unknown harness {}", key.escape_debug()))?;
                subset.insert(harness);
            }
            requested = Some(subset);
            continue;
        }
        match added_by_system(&argument) {
            Some(SystemArgument::Alone) => {}
            Some(SystemArgument::WithValue) => {
                arguments.next();
            }
            None => {
                return Err(format!(
                    "unknown argument {}; use {HARNESSES} or {HARNESSES}=codex,claude,antigravity",
                    argument.to_string_lossy().escape_debug()
                ));
            }
        }
    }
    Ok(Launch {
        harnesses: requested.unwrap_or_else(default_harnesses),
    })
}

/// The shape of an argument the system adds to an app launch by itself.
#[derive(Debug, PartialEq, Eq)]
enum SystemArgument {
    /// The process serial number older launch paths pass.
    Alone,
    /// A user default given as a name and a value.
    WithValue,
}

/// Recognises what macOS itself may add, so such a launch still opens the app.
fn added_by_system(argument: &OsString) -> Option<SystemArgument> {
    let argument = argument.to_str()?;
    if argument.starts_with("-psn_") {
        Some(SystemArgument::Alone)
    } else if argument.starts_with("-NS") || argument.starts_with("-Apple") {
        Some(SystemArgument::WithValue)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(arguments: &[&str]) -> Result<Launch, String> {
        launch(arguments.iter().map(OsString::from))
    }

    #[test]
    fn a_plain_launch_and_the_harness_switch_are_accepted() {
        assert_eq!(
            read(&[]),
            Ok(Launch {
                harnesses: HarnessSet::NONE
            })
        );
        assert_eq!(
            read(&["--harnesses"]),
            Ok(Launch {
                harnesses: HarnessSet::ALL
            })
        );
    }

    #[test]
    fn the_owner_can_enable_codex_alone() {
        assert_eq!(
            read(&["--harnesses=codex"]),
            Ok(Launch {
                harnesses: HarnessSet::CODEX_ONLY
            })
        );
        assert!(read(&["--harnesses=codex,wrong"]).is_err());
        assert!(read(&["--harnesses="]).is_err());
    }

    #[test]
    fn what_the_system_adds_to_a_launch_is_skipped() {
        assert_eq!(
            read(&["-psn_0_12345"]),
            Ok(Launch {
                harnesses: HarnessSet::NONE
            })
        );
        assert_eq!(
            read(&["-NSDocumentRevisionsDebugMode", "YES", "--harnesses"]),
            Ok(Launch {
                harnesses: HarnessSet::ALL
            })
        );
        assert_eq!(
            read(&["-AppleLanguages", "(en)"]),
            Ok(Launch {
                harnesses: HarnessSet::NONE
            })
        );
        assert!(read(&["-NSQuitAlwaysKeepsWindows", "NO", "extra"]).is_err());
    }

    #[test]
    fn anything_else_is_refused_instead_of_opening_the_app() {
        for arguments in [
            &["snapshot delegation-checks"][..],
            &["--help"],
            &["--harnesses", "extra"],
            &["snapshot", "shell-many"],
        ] {
            assert!(read(arguments).is_err(), "{arguments:?}");
        }
    }
}
