//! Runs discovery independently of the engine's command loop and publishes
//! launch plans only from the most recent requested run.

mod versions;

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use avcode_discovery::{EnvironmentError, InspectedHarness, LaunchFailure, Search};
use avcode_events::{
    DiscoveryFailure, DiscoveryResult, Harness, LoginState, ProbeFailure, RejectionKind,
    VersionState,
};
use tokio::task::JoinSet;

use crate::discovery_environment::ShellEnvironment;
use crate::harness_process::{LaunchGuard, LaunchPlan};
use crate::{AcpConfig, ClaudeConfig, CodexConfig, DiscoveryEnvironment};
use versions::Versions;

pub(crate) struct Discovery {
    environment: Option<Arc<DiscoveryEnvironment>>,
    worker: JoinSet<Run>,
    refresh_pending: bool,
    versions: Arc<Versions>,
    selections: [Selection; 3],
}

impl Discovery {
    pub(crate) fn new(environment: Option<DiscoveryEnvironment>) -> Self {
        let initial = if environment.is_some() {
            Unavailable::Pending
        } else {
            Unavailable::Disabled
        };
        Self {
            environment: environment.map(Arc::new),
            worker: JoinSet::new(),
            refresh_pending: false,
            versions: Arc::default(),
            selections: std::array::from_fn(|_| Selection {
                guard: LaunchGuard::default(),
                unavailable: initial,
            }),
        }
    }

    pub(crate) fn start(&mut self) {
        if self.worker.is_empty() {
            self.start_worker();
        } else {
            self.refresh_pending = true;
        }
    }

    fn start_worker(&mut self) {
        if let Some(environment) = &self.environment {
            let environment = Arc::clone(environment);
            let versions = Arc::clone(&self.versions);
            self.worker
                .spawn(async move { Run::discover(&environment, &versions).await });
        }
    }

    pub(crate) fn enabled(&self) -> bool {
        self.environment.is_some()
    }

    pub(crate) async fn finished(&mut self) -> Option<DiscoveryResult> {
        loop {
            let run = self.worker.join_next().await?.unwrap_or_else(|error| {
                log::warn!("discovery worker stopped: {error}");
                Run::failed(DiscoveryFailure::WorkerStopped)
            });
            if let Some(versions) = run.versions {
                self.versions = Arc::new(versions);
            }
            // Requests that arrive during one run share a follow-up run. The
            // old result may describe a login that changed during that probe.
            if std::mem::take(&mut self.refresh_pending) {
                self.start_worker();
                continue;
            }
            if let ShellEnvironment::Fallback(reason) = run.shell {
                log::warn!("{reason}");
            }
            for (selection, outcome) in self.selections.iter_mut().zip(run.launches) {
                selection.apply(outcome);
            }
            return Some(run.result);
        }
    }

    pub(crate) fn claude_config(&self) -> Result<ClaudeConfig, DiscoveryUnavailable> {
        let (path, guard) = self.selected(0, Harness::ClaudeCode)?;
        Ok(ClaudeConfig::new(path).discovered(guard))
    }

    pub(crate) fn codex_config(&self) -> Result<CodexConfig, DiscoveryUnavailable> {
        let (path, guard) = self.selected(1, Harness::Codex)?;
        Ok(CodexConfig::new(path).discovered(guard))
    }

    pub(crate) fn antigravity_config(&self) -> Result<AcpConfig, String> {
        let (path, guard) = self
            .selected(2, Harness::Antigravity)
            .map_err(|error| error.to_string())?;
        Ok(AcpConfig::antigravity(path).discovered(guard))
    }

    fn selected(
        &self,
        index: usize,
        harness: Harness,
    ) -> Result<(PathBuf, LaunchGuard), DiscoveryUnavailable> {
        if !self.worker.is_empty() {
            return Err(DiscoveryUnavailable(Unavailable::Pending, harness));
        }
        let selection = &self.selections[index];
        let plan = selection
            .guard
            .current()
            .map_err(|_| DiscoveryUnavailable(selection.unavailable, harness))?;
        plan.verify(&plan.executable)
            .map_err(|reason| DiscoveryUnavailable(Unavailable::Launch(reason), harness))?;
        Ok((plan.executable.clone(), selection.guard.clone()))
    }
}

struct Selection {
    guard: LaunchGuard,
    unavailable: Unavailable,
}

impl Selection {
    fn apply(&mut self, outcome: Result<LaunchPlan, Unavailable>) {
        match outcome {
            Ok(plan) => self.guard.replace(plan),
            Err(unavailable) => {
                self.unavailable = unavailable;
                self.guard.unavailable(match unavailable {
                    Unavailable::Launch(failure) => failure,
                    _ => LaunchFailure::DiscoveryRequired,
                });
            }
        }
    }
}

struct Run {
    result: DiscoveryResult,
    launches: [Result<LaunchPlan, Unavailable>; 3],
    versions: Option<Versions>,
    shell: ShellEnvironment,
}

impl Run {
    async fn discover(environment: &DiscoveryEnvironment, previous: &Versions) -> Self {
        let Ok((mut probes, _directory)) = environment.probe_inputs() else {
            return Self::failed(DiscoveryFailure::ProbeDirectoryUnavailable);
        };
        let shell = environment.prepare_shell(&mut probes).await;
        let search = match Search::new(&probes) {
            Ok(search) => environment.configure_search(search),
            Err(EnvironmentError::RelativeHome) => {
                return Self::failed(DiscoveryFailure::RelativeHome);
            }
            Err(EnvironmentError::RelativeProbeDirectory) => {
                return Self::failed(DiscoveryFailure::RelativeProbeDirectory);
            }
        };
        let mut inspected = search.inspect().await;
        let versions = previous.reconcile(&mut inspected);
        versions::check_floors(&mut inspected);
        let launches = inspected
            .each_ref()
            .map(|harness| launch_plan(&search, harness));
        Self {
            launches,
            versions: Some(versions),
            shell,
            result: DiscoveryResult::Completed {
                harnesses: inspected.map(|result| result.report).into(),
            },
        }
    }

    fn failed(reason: DiscoveryFailure) -> Self {
        Self {
            result: DiscoveryResult::Failed { reason },
            launches: std::array::from_fn(|_| Err(Unavailable::DiscoveryFailed(reason))),
            versions: None,
            shell: ShellEnvironment::Inherited,
        }
    }
}

fn launch_plan(
    search: &Search<'_>,
    inspected: &InspectedHarness,
) -> Result<LaunchPlan, Unavailable> {
    let installation = inspected.report.preferred().ok_or(Unavailable::Missing)?;
    let evidence = inspected.evidence.first().ok_or(Unavailable::Missing)?;
    if matches!(installation.version, VersionState::UpdateNeeded { .. }) {
        return Err(Unavailable::Launch(LaunchFailure::UpdateNeeded));
    }
    if let Some(failure) = evidence.launch_failure {
        return Err(Unavailable::Launch(failure));
    }
    match installation.login {
        LoginState::SignedIn { .. } => {}
        LoginState::NotSignedIn => return Err(Unavailable::SignedOut),
        LoginState::CouldNotTell { reason } => return Err(Unavailable::LoginIndeterminate(reason)),
        LoginState::Unknown => return Err(Unavailable::LoginIndeterminate(ProbeFailure::Unknown)),
    }
    let executable = &installation.executable;
    let variables = search
        .launch_variables(inspected.report.harness, executable)
        .map_err(|_| Unavailable::InvalidPath)?;
    Ok(LaunchPlan::new(
        executable.clone(),
        evidence.identity.clone(),
        variables,
    ))
}

#[derive(Clone, Copy)]
enum Unavailable {
    Disabled,
    Pending,
    Missing,
    SignedOut,
    LoginIndeterminate(ProbeFailure),
    DiscoveryFailed(DiscoveryFailure),
    InvalidPath,
    Launch(LaunchFailure),
}

pub(crate) struct DiscoveryUnavailable(Unavailable, Harness);

impl DiscoveryUnavailable {
    pub(crate) fn kind(&self) -> RejectionKind {
        match self.0 {
            Unavailable::Launch(LaunchFailure::UpdateNeeded) => RejectionKind::HarnessUpdateNeeded,
            _ => RejectionKind::HarnessNotReady,
        }
    }
}

impl fmt::Display for DiscoveryUnavailable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self.1 {
            Harness::ClaudeCode => "Claude Code",
            Harness::Codex => "Codex",
            Harness::Antigravity => "Antigravity",
            Harness::Unknown => "The harness",
        };
        match self.0 {
            Unavailable::Disabled => write!(
                f,
                "{name} has no configured executable because discovery is switched off."
            ),
            Unavailable::Pending => write!(
                f,
                "{name} discovery is still running. Try again when it finishes."
            ),
            Unavailable::Missing => write!(
                f,
                "{name} was not found. Install it and run discovery again."
            ),
            Unavailable::SignedOut => write!(
                f,
                "The preferred {name} installation is signed out. Sign in using the harness CLI, then run discovery again."
            ),
            Unavailable::LoginIndeterminate(reason) => {
                write!(f, "Could not check whether {name} is signed in. {reason}")
            }
            Unavailable::DiscoveryFailed(reason) => {
                write!(f, "Could not discover {name}. {reason}")
            }
            Unavailable::InvalidPath => write!(
                f,
                "Could not prepare the executable search path for {name}."
            ),
            Unavailable::Launch(reason) => write!(f, "{name}: {reason}"),
        }
    }
}
