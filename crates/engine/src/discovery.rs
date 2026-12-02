//! Runs discovery independently of the engine's command loop and publishes
//! launch plans only from the most recent requested run.

mod admission;
mod versions;

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use avcode_discovery::{ExecutableIdentity, LaunchFailure};
use avcode_events::{
    CatalogueInstallation, DiscoveryFailure, DiscoveryResult, Harness, HarnessSet, LoginState,
    ProbeFailure, Readiness, RejectionKind,
};
use tokio::task::JoinSet;

use crate::harness_process::{LaunchGuard, LaunchPlan};
use crate::{AcpConfig, ClaudeConfig, CodexConfig, DiscoveryEnvironment};
use admission::Run;
use versions::Versions;

pub(crate) struct Discovery {
    environment: Option<Arc<DiscoveryEnvironment>>,
    worker: JoinSet<Run>,
    refresh_pending: bool,
    versions: Arc<Versions>,
    selections: [Selection; 3],
    pins: [Option<PathBuf>; 3],
}

impl Discovery {
    pub(crate) fn new(environment: Option<DiscoveryEnvironment>) -> Self {
        let initial = if environment
            .as_ref()
            .is_some_and(|inputs| !inputs.harnesses.is_empty())
        {
            Unavailable::Pending
        } else {
            Unavailable::Disabled
        };
        Self {
            pins: environment
                .as_ref()
                .map(|inputs| inputs.pins.clone())
                .unwrap_or_default(),
            environment: environment.map(Arc::new),
            worker: JoinSet::new(),
            refresh_pending: false,
            versions: Arc::default(),
            selections: std::array::from_fn(|_| Selection {
                guard: LaunchGuard::default(),
                unavailable: initial,
                observation: None,
                generation: 0,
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
        if let Some(environment) = self
            .environment
            .as_ref()
            .filter(|inputs| !inputs.harnesses.is_empty())
        {
            let environment = Arc::clone(environment);
            let versions = Arc::clone(&self.versions);
            let pins = self.pins.clone();
            self.worker
                .spawn(async move { Run::discover(&environment, &versions, &pins).await });
        }
    }

    pub(crate) fn enabled(&self) -> bool {
        self.environment
            .as_ref()
            .is_some_and(|inputs| !inputs.harnesses.is_empty())
    }

    pub(crate) fn pin(&mut self, harness: Harness, path: Option<PathBuf>) {
        let Some(index) = harness.index().filter(|_| {
            self.environment
                .as_ref()
                .is_some_and(|inputs| inputs.harnesses.contains(harness))
        }) else {
            return;
        };
        if path.as_ref().is_none_or(|path| path.is_absolute()) && self.pins[index] != path {
            self.pins[index] = path;
            self.start();
        }
    }

    pub(crate) async fn finished(&mut self) -> Option<(DiscoveryResult, Vec<Harness>)> {
        loop {
            let run = self.worker.join_next().await?.unwrap_or_else(|error| {
                log::warn!("discovery worker stopped: {error}");
                Run::failed(
                    DiscoveryFailure::WorkerStopped,
                    self.environment
                        .as_ref()
                        .map_or(HarnessSet::NONE, |inputs| inputs.harnesses),
                )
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
            let mut stale = Vec::new();
            if let DiscoveryResult::Completed { harnesses, warning } = &run.result {
                if let Some(warning) = warning {
                    log::warn!("{warning}");
                }
                for report in harnesses {
                    if let Some(index) = report.harness.index()
                        && report.cleared_pin.is_some()
                        && self.pins[index] == report.cleared_pin
                    {
                        self.pins[index] = None;
                    }
                }
            }
            for (index, selection) in self.selections.iter_mut().enumerate() {
                if let Some(observed) = &run.observations[index]
                    && selection.observe(observed.clone())
                {
                    stale.push(Harness::KNOWN[index]);
                }
            }
            for (selection, outcome) in self.selections.iter_mut().zip(run.launches) {
                selection.apply(outcome);
            }
            return Some((run.result, stale));
        }
    }

    pub(crate) fn catalogue_installation(&self, harness: Harness) -> Option<CatalogueInstallation> {
        let Observation::Found {
            identity, login, ..
        } = self.selections[harness.index()?].observation.as_ref()?
        else {
            return None;
        };
        Some(CatalogueInstallation {
            file: identity.stamp(),
            login: *login,
        })
    }

    pub(crate) fn catalogue_generation(&self, harness: Harness) -> Option<u64> {
        Some(self.selections[harness.index()?].generation)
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
        if self.environment.as_ref().is_some_and(|inputs| {
            !inputs.harnesses.is_empty() && !inputs.harnesses.contains(harness)
        }) {
            return Err(DiscoveryUnavailable(Unavailable::Skipped, harness));
        }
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
    observation: Option<Observation>,
    generation: u64,
}

#[derive(Clone)]
enum Observation {
    Missing,
    Found {
        path: PathBuf,
        identity: ExecutableIdentity,
        login: Option<LoginState>,
    },
}

impl Observation {
    fn preserve_login(&mut self, previous: &Self) -> bool {
        match (previous, self) {
            (Self::Missing, Self::Missing) => false,
            (
                Self::Found {
                    path: old_path,
                    identity: old_file,
                    login: old_login,
                },
                Self::Found {
                    path,
                    identity,
                    login,
                },
            ) if path == old_path && identity == old_file => {
                let changed = old_login.is_some() && login.is_some() && *login != *old_login;
                if login.is_none() {
                    *login = *old_login;
                }
                changed
            }
            _ => true,
        }
    }
}

impl Selection {
    fn observe(&mut self, mut observed: Observation) -> bool {
        let stale = self
            .observation
            .as_ref()
            .is_some_and(|previous| observed.preserve_login(previous));
        self.observation = Some(observed);
        if stale {
            self.generation = self.generation.saturating_add(1);
        }
        stale
    }

    fn apply(&mut self, outcome: Result<LaunchPlan, Unavailable>) {
        match outcome {
            Ok(plan) => self.guard.replace(plan),
            Err(unavailable) => {
                self.unavailable = unavailable;
                self.guard.unavailable(match unavailable {
                    unavailable if unavailable.update_needed() => LaunchFailure::UpdateNeeded,
                    Unavailable::Launch(failure) => failure,
                    _ => LaunchFailure::DiscoveryRequired,
                });
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Unavailable {
    Disabled,
    Skipped,
    Pending,
    Missing,
    SignedOut,
    LoginIndeterminate(ProbeFailure),
    DiscoveryFailed(DiscoveryFailure),
    InvalidPath,
    InvalidPin,
    CodexFloorPrerelease,
    Launch(LaunchFailure),
}

impl Unavailable {
    fn readiness(self, harness: Harness) -> Readiness {
        let reason = || DiscoveryUnavailable(self, harness).to_string();
        match self {
            Self::Skipped | Self::Disabled => Readiness::NotChecked,
            Self::Missing => Readiness::NotInstalled,
            Self::SignedOut => Readiness::SignedOut,
            _ if self.update_needed() => Readiness::UpdateNeeded { reason: reason() },
            _ => Readiness::CouldNotCheck { reason: reason() },
        }
    }

    fn update_needed(self) -> bool {
        matches!(
            self,
            Self::Launch(LaunchFailure::UpdateNeeded | LaunchFailure::UnsupportedCommand)
                | Self::CodexFloorPrerelease
                | Self::LoginIndeterminate(ProbeFailure::UnsupportedProtocolVersion { .. })
        )
    }
}

pub(crate) struct DiscoveryUnavailable(Unavailable, Harness);

impl DiscoveryUnavailable {
    pub(crate) fn kind(&self) -> RejectionKind {
        if self.0.update_needed() {
            RejectionKind::HarnessUpdateNeeded
        } else {
            RejectionKind::HarnessNotReady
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
            Unavailable::Skipped => write!(f, "{name} was not included in this discovery run."),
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
            Unavailable::InvalidPin => write!(f, "Could not check the pinned {name} executable."),
            Unavailable::CodexFloorPrerelease => {
                let floor = crate::harness_version::MIN_CODEX_VERSION;
                write!(
                    f,
                    "This is a pre-release build of Codex v{floor}, the oldest release avcode can verify. Install a released Codex CLI v{floor} or later alongside it, or a build of a later version. Sign in, then refresh. Discovery selects a ready installation automatically when no installation is pinned."
                )
            }
            Unavailable::Launch(reason) => write!(f, "{name}: {reason}"),
        }
    }
}
