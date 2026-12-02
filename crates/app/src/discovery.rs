//! Projects discovery results into choices for the new thread.

use std::path::PathBuf;

use avcode_events::{
    DiscoveryResult, DriverSpec, Harness, HarnessDiscovery, LoginState, ProbeFailure, VersionState,
};

pub(crate) const REAL_HARNESSES_OFF: &str = "Real harnesses are off.";

#[derive(Debug, Default)]
pub(crate) enum Discovery {
    #[default]
    Disabled,
    Checking,
    Finished(DiscoveryResult),
}

impl Discovery {
    pub(crate) fn draft_driver(&self, remembered: Option<&DriverSpec>) -> DriverSpec {
        if let Some(driver) = remembered.filter(|driver| {
            matches!(driver, DriverSpec::Scripted { .. })
                || self
                    .choices()
                    .any(|choice| &choice.driver == *driver && choice.status.ready())
        }) {
            return driver.clone();
        }
        self.choices()
            .find(|choice| choice.status.ready())
            .map_or_else(
                || DriverSpec::Scripted {
                    script: "markdown-tour".into(),
                },
                |choice| choice.driver,
            )
    }

    pub(crate) fn can_refresh(&self) -> bool {
        !matches!(self, Self::Disabled | Self::Checking)
    }

    pub(crate) fn refresh(&mut self) -> bool {
        if !self.can_refresh() {
            return false;
        }
        *self = Self::Checking;
        true
    }

    pub(crate) fn message(&self) -> Option<String> {
        match self {
            Self::Disabled | Self::Finished(DiscoveryResult::Disabled) => {
                Some(REAL_HARNESSES_OFF.into())
            }
            Self::Checking => Some("Checking installed harnesses and their sign-ins…".into()),
            Self::Finished(DiscoveryResult::Completed { .. }) => self
                .choices()
                .next()
                .is_none()
                .then(|| "No harnesses found.".into()),
            Self::Finished(DiscoveryResult::Failed { reason }) => Some(reason.to_string()),
            Self::Finished(DiscoveryResult::Unknown) => {
                Some("Couldn’t check harnesses. Refresh to try again.".into())
            }
        }
    }

    pub(crate) fn choices(&self) -> impl Iterator<Item = HarnessChoice> + '_ {
        let harnesses = match self {
            Self::Finished(DiscoveryResult::Completed { harnesses }) => harnesses.as_slice(),
            _ => &[],
        };
        harnesses
            .iter()
            .filter(|item| item.harness != Harness::Unknown)
            .map(choice)
    }

    pub(crate) fn update_needed(&self, driver: &DriverSpec) -> String {
        let detail = match self {
            Self::Finished(DiscoveryResult::Completed { harnesses }) => harnesses
                .iter()
                .find(|found| &choice(found).driver == driver)
                .and_then(HarnessDiscovery::preferred)
                .and_then(|installation| match &installation.version {
                    VersionState::UpdateNeeded { version, minimum } => Some((version, minimum)),
                    _ => None,
                }),
            _ => None,
        };
        detail.map_or_else(
            || "Update needed. Update this harness, then refresh the harness list.".into(),
            |(version, minimum)| {
                format!(
                    "Update needed. {} {} is installed. Version {} or later is required.",
                    label(driver),
                    crate::permission::visible_controls(version),
                    crate::permission::visible_controls(minimum)
                )
            },
        )
    }

    pub(crate) fn apply(&mut self, result: DiscoveryResult) {
        *self = match result {
            DiscoveryResult::Disabled => Self::Disabled,
            result => Self::Finished(result),
        }
    }
}

pub(crate) fn instructions(driver: &DriverSpec) -> Option<&'static str> {
    Some(match driver {
        DriverSpec::Claude => "https://code.claude.com/docs/en/quickstart",
        DriverSpec::Codex => "https://developers.openai.com/codex/cli",
        DriverSpec::Antigravity => "https://antigravity.google/docs/cli-getting-started",
        _ => return None,
    })
}

#[derive(Debug)]
pub(crate) struct HarnessChoice {
    pub(crate) driver: DriverSpec,
    pub(crate) status: Availability,
    /// Where the installation avcode would launch lives, as discovery
    /// found it.
    pub(crate) path: Option<PathBuf>,
}

impl HarnessChoice {
    pub(crate) fn settings_detail(&self) -> String {
        match self.status {
            Availability::Missing => format!("Install {}, then refresh.", label(&self.driver)),
            Availability::SignedOut if self.driver == DriverSpec::Antigravity => {
                "Open the Antigravity CLI in Terminal and follow its sign-in steps, then refresh."
                    .into()
            }
            Availability::SignedOut => format!(
                "Sign in to {} in Terminal, then refresh.",
                label(&self.driver)
            ),
            _ => self.status.detail(),
        }
    }

    pub(crate) fn sign_in_command(&self) -> Option<String> {
        if self.status != Availability::SignedOut {
            return None;
        }
        let path = self
            .path
            .as_ref()
            .filter(|path| path.is_absolute())?
            .to_str()?;
        if path.chars().any(char::is_control) {
            return None;
        }
        let suffix = match self.driver {
            DriverSpec::Claude => " auth login",
            DriverSpec::Codex => " login",
            DriverSpec::Antigravity => "",
            _ => return None,
        };
        let quoted = path.replace('\'', "'\\''");
        Some(format!("'{quoted}'{suffix}"))
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Availability {
    Ready(String),
    Missing,
    SignedOut,
    Unsupported,
    Unchecked(&'static str),
}

impl Availability {
    pub(crate) fn ready(&self) -> bool {
        matches!(self, Self::Ready(_))
    }

    pub(crate) fn issue(&self) -> Option<&'static str> {
        match self {
            Self::Ready(_) => None,
            Self::Missing => Some("Not installed"),
            Self::SignedOut => Some("Signed out"),
            Self::Unsupported => Some("Update needed"),
            Self::Unchecked(_) => Some("Couldn’t check"),
        }
    }

    pub(crate) fn detail(&self) -> String {
        match self {
            Self::Ready(version) => format!("Signed in · {version}"),
            Self::Missing => "Install this harness, then refresh.".into(),
            Self::SignedOut => "Sign in with this harness’s CLI, then refresh.".into(),
            Self::Unsupported => "Update this harness to a supported version, then refresh.".into(),
            Self::Unchecked(reason) => format!("{reason} Refresh to try again."),
        }
    }
}

fn choice(found: &HarnessDiscovery) -> HarnessChoice {
    let driver = match found.harness {
        Harness::ClaudeCode => DriverSpec::Claude,
        Harness::Codex => DriverSpec::Codex,
        Harness::Antigravity => DriverSpec::Antigravity,
        Harness::Unknown => DriverSpec::Unknown,
    };
    let status = match found.preferred() {
        None => Availability::Missing,
        Some(installation) => match (&installation.login, &installation.version) {
            (_, VersionState::UpdateNeeded { .. }) => Availability::Unsupported,
            (LoginState::NotSignedIn, _) => Availability::SignedOut,
            (LoginState::CouldNotTell { reason }, _) => probe_status(*reason),
            (LoginState::SignedIn { .. }, VersionState::Known { version }) => {
                Availability::Ready(version.clone())
            }
            (
                LoginState::SignedIn { .. },
                VersionState::CouldNotTell {
                    reason: ProbeFailure::UnrecognizedOutput,
                },
            ) if found.harness == Harness::ClaudeCode => {
                Availability::Ready("Version unknown".into())
            }
            (_, VersionState::CouldNotTell { reason }) => probe_status(*reason),
            _ => Availability::Unchecked("Couldn’t check this installation."),
        },
    };
    let path = found
        .preferred()
        .map(|installation| installation.executable.clone());
    HarnessChoice {
        driver,
        status,
        path,
    }
}

fn probe_status(reason: ProbeFailure) -> Availability {
    match reason {
        ProbeFailure::UnsupportedProtocolVersion { .. } => Availability::Unsupported,
        ProbeFailure::VersionUnavailable => Availability::Unchecked("Couldn’t read the version."),
        ProbeFailure::TimedOut => Availability::Unchecked("The check timed out."),
        ProbeFailure::Spawn { .. } => Availability::Unchecked("Couldn’t start this harness."),
        _ => Availability::Unchecked("Couldn’t check this installation."),
    }
}

pub(crate) fn label(driver: &DriverSpec) -> &'static str {
    match driver {
        DriverSpec::Claude => "Claude Code",
        DriverSpec::Codex => "Codex",
        DriverSpec::Antigravity => "Antigravity",
        DriverSpec::Scripted { .. } => "Demo",
        DriverSpec::Unknown => "Unknown harness",
    }
}

#[cfg(test)]
mod tests {
    use avcode_events::Installation;

    use super::*;

    fn installed(harness: Harness, login: LoginState) -> HarnessDiscovery {
        HarnessDiscovery {
            harness,
            installations: vec![Installation {
                executable: PathBuf::from("/usr/local/bin/harness"),
                real_path: PathBuf::from("/usr/local/bin/harness"),
                version: VersionState::Known {
                    version: "1.2.3".into(),
                },
                login,
            }],
        }
    }

    #[test]
    fn signed_out_guidance_names_the_harness() {
        for (harness, name, suffix) in [
            (Harness::Codex, "Codex", " login"),
            (Harness::ClaudeCode, "Claude Code", " auth login"),
            (Harness::Antigravity, "Antigravity", ""),
        ] {
            let mut discovery = installed(harness, LoginState::NotSignedIn);
            discovery.installations[0].executable = PathBuf::from("/Tools/O'Neil Tools/harness");
            let signed_out = choice(&discovery);
            assert!(signed_out.settings_detail().contains(name));
            assert_eq!(
                signed_out.sign_in_command(),
                Some(format!(r"'/Tools/O'\''Neil Tools/harness'{suffix}"))
            );
        }
    }

    #[test]
    fn discovery_preserves_search_precedence_and_explains_unavailable_choices() {
        let signed_in = LoginState::SignedIn {
            kind: Default::default(),
        };
        let mut claude = installed(Harness::ClaudeCode, LoginState::NotSignedIn);
        claude
            .installations
            .extend(installed(Harness::ClaudeCode, signed_in).installations);
        let codex = installed(Harness::Codex, signed_in);
        let gravity = installed(
            Harness::Antigravity,
            LoginState::CouldNotTell {
                reason: ProbeFailure::UnsupportedProtocolVersion { version: 2 },
            },
        );
        let discovery = Discovery::Finished(DiscoveryResult::Completed {
            harnesses: vec![
                claude,
                codex,
                gravity,
                installed(Harness::Unknown, signed_in),
            ],
        });
        let choices = discovery.choices().collect::<Vec<_>>();
        assert_eq!(choices.len(), 3);
        assert_eq!(choices[0].status, Availability::SignedOut);
        assert!(
            choices[0]
                .status
                .detail()
                .contains("Sign in with this harness’s CLI")
        );
        assert_eq!(choices[1].status, Availability::Ready("1.2.3".into()));
        assert!(choices[1].status.ready());
        assert_eq!(choices[2].status, Availability::Unsupported);
        assert!(!choices[2].status.ready());
    }

    #[test]
    fn missing_and_unchecked_harnesses_are_not_choices_for_starting() {
        let missing = HarnessDiscovery {
            harness: Harness::ClaudeCode,
            installations: Vec::new(),
        };
        let slow = installed(
            Harness::Codex,
            LoginState::CouldNotTell {
                reason: ProbeFailure::TimedOut,
            },
        );
        let state = Discovery::Finished(DiscoveryResult::Completed {
            harnesses: vec![missing, slow],
        });
        let statuses = state
            .choices()
            .map(|choice| choice.status)
            .collect::<Vec<_>>();
        assert_eq!(
            statuses,
            [
                Availability::Missing,
                Availability::Unchecked("The check timed out.")
            ]
        );
        assert!(statuses.iter().all(|status| !status.ready()));
        assert!(state.can_refresh());
        assert!(!Discovery::Checking.can_refresh());
        assert!(!Discovery::Disabled.can_refresh());
    }

    #[test]
    fn disabled_discovery_clears_a_result_and_explains_the_current_state() {
        let mut discovery = Discovery::Checking;
        discovery.apply(DiscoveryResult::Disabled);
        assert_eq!(
            discovery.message().as_deref(),
            Some("Real harnesses are off.")
        );
        assert!(!discovery.can_refresh());
        assert!(discovery.choices().next().is_none());
    }

    #[test]
    fn an_empty_or_unrecognized_list_of_harnesses_has_an_empty_state() {
        for harnesses in [
            vec![],
            vec![installed(Harness::Unknown, LoginState::NotSignedIn)],
        ] {
            let mut discovery = Discovery::Checking;
            discovery.apply(DiscoveryResult::Completed { harnesses });
            assert_eq!(discovery.message().as_deref(), Some("No harnesses found."));
            assert!(discovery.choices().next().is_none());
        }
    }

    #[test]
    fn discovery_failure_includes_the_reason() {
        let mut discovery = Discovery::Checking;
        discovery.apply(DiscoveryResult::Failed {
            reason: avcode_events::DiscoveryFailure::RelativeHome,
        });
        assert_eq!(
            discovery.message().as_deref(),
            Some("Discovery needs an absolute home directory.")
        );
        assert!(discovery.can_refresh());
    }

    #[test]
    fn unrecognized_discovery_results_have_a_general_message() {
        let mut discovery = Discovery::Checking;
        discovery.apply(DiscoveryResult::Unknown);
        assert_eq!(
            discovery.message().as_deref(),
            Some("Couldn’t check harnesses. Refresh to try again.")
        );
        assert!(discovery.choices().next().is_none());
    }
}
