//! Projects the engine's readiness result into the Settings cards and harness shelf.

mod recheck;

use std::path::Path;

use avcode_events::{
    DiscoveryResult, DriverSpec, Harness, HarnessDiscovery, Installation, LoginKind, LoginState,
    Readiness,
};

pub(crate) use recheck::Recheck;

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
        self.ready_driver().unwrap_or_else(|| DriverSpec::Scripted {
            script: "markdown-tour".into(),
        })
    }

    pub(crate) fn ready_driver(&self) -> Option<DriverSpec> {
        self.choices()
            .find(|choice| choice.status.ready())
            .map(|choice| choice.driver)
    }

    pub(crate) fn can_refresh(&self) -> bool {
        matches!(self, Self::Finished(result) if *result != DiscoveryResult::Disabled)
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
            Self::Finished(DiscoveryResult::Completed { warning, .. }) => {
                warning.clone().or_else(|| {
                    self.choices()
                        .next()
                        .is_none()
                        .then(|| "No harnesses found.".into())
                })
            }
            Self::Finished(DiscoveryResult::Failed { reason, .. }) => Some(reason.to_string()),
            Self::Finished(DiscoveryResult::Unknown) => {
                Some("Couldn’t check harnesses. Refresh to try again.".into())
            }
        }
    }

    pub(crate) fn choices(&self) -> impl Iterator<Item = HarnessChoice<'_>> + '_ {
        let harnesses = match self {
            Self::Finished(
                DiscoveryResult::Completed { harnesses, .. }
                | DiscoveryResult::Failed { harnesses, .. },
            ) => harnesses.as_slice(),
            _ => &[],
        };
        harnesses.iter().filter_map(HarnessChoice::new)
    }

    pub(crate) fn update_needed(&self, driver: &DriverSpec) -> String {
        self.choices()
            .find(|choice| &choice.driver == driver)
            .and_then(|choice| choice.update_detail())
            .unwrap_or_else(|| "Update this harness, then refresh the harness list.".into())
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

pub(crate) struct HarnessChoice<'a> {
    pub(crate) driver: DriverSpec,
    pub(crate) status: &'a Readiness,
    pub(crate) report: &'a HarnessDiscovery,
}

impl<'a> HarnessChoice<'a> {
    fn new(report: &'a HarnessDiscovery) -> Option<Self> {
        let driver = match report.harness {
            Harness::ClaudeCode => DriverSpec::Claude,
            Harness::Codex => DriverSpec::Codex,
            Harness::Antigravity => DriverSpec::Antigravity,
            Harness::Unknown => return None,
        };
        Some(Self {
            driver,
            status: report.readiness(),
            report,
        })
    }

    pub(crate) fn version(&self) -> Option<String> {
        self.report
            .preferred()
            .map(|installation| release_label(installation.version.release()))
    }

    pub(crate) fn detail(&self) -> String {
        let status = self.status_detail();
        match self.search_order_note() {
            Some(note) => format!("{status}\n{note}"),
            None => status,
        }
    }

    pub(crate) fn search_order_note(&self) -> Option<String> {
        let selected = self.report.selected.filter(|&index| index > 0)?;
        let selected = shown_path(&self.report.installations.get(selected)?.executable);
        let first = shown_path(&self.report.installations.first()?.executable);
        Some(format!("Using {selected}. Search finds {first} first."))
    }

    pub(crate) fn status_detail(&self) -> String {
        match self.status {
            Readiness::Ready => self
                .report
                .preferred()
                .map_or("Ready".into(), |installation| match installation.login {
                    LoginState::SignedIn {
                        kind: LoginKind::SubscriptionLogin,
                    } => "Signed in with a subscription".into(),
                    LoginState::SignedIn {
                        kind: LoginKind::ApiKey,
                    } => "Signed in with an API key".into(),
                    _ => "Signed in · method unspecified".into(),
                }),
            Readiness::NotInstalled => format!("Install {}, then refresh.", label(&self.driver)),
            Readiness::NotChecked => "This launch hasn’t enabled checks for this harness.".into(),
            Readiness::SignedOut if self.driver == DriverSpec::Antigravity => {
                "Open the Antigravity CLI in Terminal and follow its sign-in steps, then refresh."
                    .into()
            }
            Readiness::SignedOut => format!(
                "Sign in to {} in Terminal, then refresh.",
                label(&self.driver)
            ),
            Readiness::UpdateNeeded { reason } => {
                self.update_detail().unwrap_or_else(|| reason.clone())
            }
            Readiness::CouldNotCheck { reason } => reason.clone(),
            Readiness::Unknown => "Couldn’t check this installation. Refresh to try again.".into(),
        }
    }

    fn update_detail(&self) -> Option<String> {
        let Readiness::UpdateNeeded { reason } = self.status else {
            return None;
        };
        Some(
            self.report
                .preferred()
                .and_then(|installation| self.installation_update_detail(installation))
                .unwrap_or_else(|| reason.clone()),
        )
    }

    pub(crate) fn installation_update_detail(&self, installation: &Installation) -> Option<String> {
        let Readiness::UpdateNeeded { reason } = &installation.readiness else {
            return None;
        };
        let Some(floor) = self.report.minimum_release.as_deref() else {
            return Some(reason.clone());
        };
        let version = release_label(installation.version.release());
        let floor = release_label(Some(floor));
        Some(format!(
            "Installed {version}. Release floor {floor}. {reason}"
        ))
    }

    pub(crate) fn sign_in_command(&self) -> Option<String> {
        if *self.status != Readiness::SignedOut {
            return None;
        }
        let executable = &self.report.preferred()?.executable;
        let path = executable
            .as_os_str()
            .to_str()
            .filter(|_| executable.is_absolute())?;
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

pub(crate) fn shown_path(path: &Path) -> String {
    crate::permission::visible_controls(&path.to_string_lossy()).into_owned()
}

pub(crate) fn state_label(status: &Readiness) -> &'static str {
    match status {
        Readiness::Ready => "Ready",
        Readiness::NotInstalled => "Not installed",
        Readiness::NotChecked => "Not checked yet",
        Readiness::SignedOut => "Signed out",
        Readiness::UpdateNeeded { .. } => "Update needed",
        Readiness::CouldNotCheck { .. } | Readiness::Unknown => "Couldn’t check",
    }
}

pub(crate) fn release_label(release: Option<&str>) -> String {
    release.map_or_else(
        || "Version unknown".into(),
        |version| {
            format!(
                "v{}",
                crate::permission::visible_controls(version.trim_start_matches('v'))
            )
        },
    )
}

pub(crate) fn harness_for(driver: &DriverSpec) -> Option<Harness> {
    match driver {
        DriverSpec::Claude => Some(Harness::ClaudeCode),
        DriverSpec::Codex => Some(Harness::Codex),
        DriverSpec::Antigravity => Some(Harness::Antigravity),
        _ => None,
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
mod tests;
