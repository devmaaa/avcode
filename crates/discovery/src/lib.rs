//! Find installed harnesses and ask their own executables for login status.
//!
//! Discovery takes an explicit environment and uses no ambient process
//! variables. It never opens harness settings or login files.

mod acp;
mod acp_message;
mod environment;
mod executable;
mod json_object;
mod launch_failure;
mod login;
mod paths;
mod process;
mod session_environment;
mod shell_environment;
mod version;

use std::collections::HashSet;
use std::env::JoinPathsError;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

pub use avcode_events::{
    Harness, HarnessDiscovery, HarnessSet, Installation, LoginKind, LoginState, ProbeFailure,
    ProbeIoKind, Readiness, VersionState,
};
pub use environment::{Environment, EnvironmentError};
pub use executable::ExecutableIdentity;
pub use launch_failure::LaunchFailure;
pub use session_environment::{
    inherited_variables, inherited_variables_for, launch_setting_allowed,
};
pub use shell_environment::{ShellEnvironmentUnavailable, merge_launchctl_path, merge_login_shell};
use shell_environment::{safe_value, shell_names};
pub use version::valid_version;

use process::Probe;

/// Probe all three harnesses on a Tokio runtime with I/O and time enabled.
///
/// Each harness reports its installations in search order, with symlinks to a
/// previously found executable folded into the first entry. The first entry
/// is preferred even when its login check fails.
pub async fn discover(
    environment: &Environment,
) -> Result<[HarnessDiscovery; 3], EnvironmentError> {
    Ok(Search::new(environment)?.discover().await)
}

/// A discovery run and its resolved search paths. Use the same search to
/// build launch variables for a preferred installation it found.
#[derive(Debug)]
pub struct Search<'a> {
    environment: &'a Environment,
    node_bins: Vec<PathBuf>,
    configured: Vec<(Harness, &'a Path, bool)>,
    harnesses: HarnessSet,
}

impl<'a> Search<'a> {
    pub fn new(environment: &'a Environment) -> Result<Self, EnvironmentError> {
        environment.validate()?;
        Ok(Self {
            environment,
            node_bins: paths::node_bins(&environment.home),
            configured: Vec::new(),
            harnesses: HarnessSet::ALL,
        })
    }

    /// Prefer an explicit absolute launcher. An unavailable override leaves
    /// that harness unavailable rather than selecting another installation.
    pub fn with_executable(mut self, harness: Harness, executable: &'a Path) -> Self {
        self.configured.retain(|(kind, ..)| *kind != harness);
        self.configured.push((harness, executable, true));
        self
    }

    /// Probe a pin first, and keep listing other installations if it is inaccessible.
    pub fn with_pin(mut self, harness: Harness, executable: &'a Path) -> Self {
        self.configured.retain(|(kind, ..)| *kind != harness);
        self.configured.push((harness, executable, false));
        self
    }

    pub fn checking(mut self, harnesses: HarnessSet) -> Self {
        self.harnesses = harnesses;
        self
    }

    pub async fn discover(&self) -> [HarnessDiscovery; 3] {
        self.inspect().await.map(|result| result.report)
    }

    /// Returns the report and its corresponding evidence in search order.
    pub async fn inspect(&self) -> [InspectedHarness; 3] {
        let (claude, codex, antigravity) = tokio::join!(
            self.probe(Harness::ClaudeCode, "claude"),
            self.probe(Harness::Codex, "codex"),
            self.probe(Harness::Antigravity, "agy"),
        );
        [claude, codex, antigravity]
    }

    pub fn launch_variables(
        &self,
        harness: Harness,
        executable: &Path,
    ) -> Result<Vec<(OsString, OsString)>, JoinPathsError> {
        let search_dirs = paths::search_dirs(harness, self.environment, &self.node_bins);
        self.environment
            .variables_for(harness, executable, &search_dirs)
    }

    async fn probe(&self, harness: Harness, executable_name: &str) -> InspectedHarness {
        let mut inspected = InspectedHarness {
            report: HarnessDiscovery {
                harness,
                ..HarnessDiscovery::default()
            },
            evidence: Vec::new(),
        };
        if !self.harnesses.contains(harness) {
            inspected.report.without_installation = Readiness::NotChecked;
            return inspected;
        }
        let search_dirs = paths::search_dirs(harness, self.environment, &self.node_bins);
        let configured = self
            .configured
            .iter()
            .find(|(kind, ..)| *kind == harness)
            .map(|(_, path, strict)| (*path, *strict));
        let candidates = configured
            .into_iter()
            .map(|(path, _)| path.to_path_buf())
            .chain(search_dirs.iter().map(|dir| dir.join(executable_name)));
        let mut seen = HashSet::new();
        for executable in candidates {
            let Some(identity) = executable
                .is_absolute()
                .then(|| ExecutableIdentity::read(&executable))
                .flatten()
            else {
                if configured == Some((executable.as_path(), true)) {
                    break;
                }
                continue;
            };
            if seen.insert(identity.file_number()) {
                let probe = Probe::new(
                    harness,
                    self.environment,
                    &search_dirs,
                    &executable,
                    &identity,
                );
                let (mut version, mut login) = probe_installation(&probe).await;
                let changed = !identity.matches(&executable);
                if changed {
                    let reason = ProbeFailure::Spawn {
                        kind: ProbeIoKind::InvalidData,
                    };
                    version = VersionState::CouldNotTell { reason };
                    login = LoginState::CouldNotTell { reason };
                }
                let launch_failure = if changed {
                    Some(LaunchFailure::ExecutableChanged)
                } else {
                    probe.launch_failure()
                };
                drop(probe);
                inspected.report.installations.push(Installation {
                    executable,
                    real_path: identity.canonical_path().to_path_buf(),
                    version,
                    login,
                    readiness: Readiness::Unknown,
                });
                inspected.evidence.push(InstallationEvidence {
                    identity,
                    launch_failure,
                });
            }
        }
        inspected
    }
}

/// Discovery's display data, plus private-to-the-engine launch evidence.
#[derive(Debug)]
pub struct InspectedHarness {
    pub report: HarnessDiscovery,
    /// The evidence entries correspond to the reported installations by index.
    pub evidence: Vec<InstallationEvidence>,
}

/// Facts needed to verify an installation before a driver starts it.
#[derive(Debug)]
pub struct InstallationEvidence {
    pub identity: ExecutableIdentity,
    pub launch_failure: Option<LaunchFailure>,
}

async fn probe_installation(probe: &Probe<'_>) -> (VersionState, LoginState) {
    let version = version::check(probe).await;
    if probe.harness == Harness::Antigravity {
        let mut handshake_version = None;
        let login = acp::check(probe, &mut handshake_version).await;
        return (
            version_state(version.or_else(|reason| handshake_version.ok_or(reason))),
            login.unwrap_or_else(|reason| LoginState::CouldNotTell { reason }),
        );
    }
    match version {
        Ok(version) => (
            version_state(Ok(version)),
            login::check(probe)
                .await
                .unwrap_or_else(|reason| LoginState::CouldNotTell { reason }),
        ),
        Err(ProbeFailure::UnrecognizedOutput) if probe.harness == Harness::ClaudeCode => (
            version_state(version),
            login::check(probe)
                .await
                .unwrap_or_else(|reason| LoginState::CouldNotTell { reason }),
        ),
        Err(reason) => (
            version_state(Err(reason)),
            LoginState::CouldNotTell {
                reason: ProbeFailure::VersionUnavailable,
            },
        ),
    }
}

fn version_state(result: Result<String, ProbeFailure>) -> VersionState {
    match result {
        Ok(version) => VersionState::Known { version },
        Err(reason) => VersionState::CouldNotTell { reason },
    }
}
