//! Turn probe evidence into both the displayed readiness and the launch plan.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

use avcode_discovery::{InspectedHarness, InstallationEvidence, LaunchFailure, Search};
use avcode_events::{
    DiscoveryFailure, DiscoveryResult, Harness, HarnessDiscovery, HarnessSet, Installation,
    LoginState, ProbeFailure, Readiness, VersionState,
};

use crate::DiscoveryEnvironment;
use crate::harness_process::LaunchPlan;

use super::{Observation, Unavailable, versions::Versions};

pub(super) struct Run {
    pub(super) result: DiscoveryResult,
    pub(super) launches: [Result<LaunchPlan, Unavailable>; 3],
    pub(super) versions: Option<Versions>,
    pub(super) observations: [Option<Observation>; 3],
}

impl Run {
    pub(super) async fn discover(
        environment: &DiscoveryEnvironment,
        previous: &Versions,
        pins: &[Option<PathBuf>; 3],
    ) -> Self {
        let (mut probes, _directory) = match environment.probe_inputs() {
            Ok(inputs) => inputs,
            Err(reason) => return Self::failed(reason, environment.harnesses),
        };
        let warning = environment.prepare_shell(&mut probes).await;
        let Ok(search) = Search::new(&probes) else {
            return Self::failed(
                DiscoveryFailure::RelativeProbeDirectory,
                environment.harnesses,
            );
        };
        let mut search = environment.configure_search(search);
        for (index, path) in pins.iter().enumerate() {
            let harness = Harness::KNOWN[index];
            if let Some(path) = path
                .as_deref()
                .filter(|path| environment.harnesses.contains(harness) && !pin_missing(path))
            {
                search = search.with_pin(harness, path);
            }
        }
        let mut inspected = search.inspect().await;
        let versions = previous.reconcile(&mut inspected);
        super::versions::check_floors(&mut inspected);
        let mut observations = [None, None, None];
        let launches = std::array::from_fn(|index| {
            let entry = &mut inspected[index];
            let pin = pins[index]
                .as_deref()
                .filter(|_| environment.harnesses.contains(entry.report.harness));
            let pin = current_pin(entry, pin);
            let outcome = select(&search, entry, pin);
            observations[index] = observe(entry);
            outcome
        });
        Self {
            launches,
            versions: Some(versions),
            observations,
            result: DiscoveryResult::Completed {
                harnesses: inspected.map(|result| result.report).into(),
                warning,
            },
        }
    }

    pub(super) fn failed(reason: DiscoveryFailure, checked: HarnessSet) -> Self {
        let failures = Harness::KNOWN.map(|harness| {
            if checked.contains(harness) {
                Unavailable::DiscoveryFailed(reason)
            } else {
                Unavailable::Skipped
            }
        });
        let harnesses = Harness::KNOWN
            .into_iter()
            .zip(failures)
            .map(|(harness, failure)| HarnessDiscovery {
                harness,
                without_installation: failure.readiness(harness),
                ..HarnessDiscovery::default()
            })
            .collect();
        Self {
            result: DiscoveryResult::Failed { reason, harnesses },
            launches: failures.map(Err),
            versions: None,
            observations: Default::default(),
        }
    }
}

fn pin_missing(path: &Path) -> bool {
    path.metadata()
        .is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
}

fn current_pin<'a>(entry: &mut InspectedHarness, pin: Option<&'a Path>) -> Option<&'a Path> {
    let path = pin?;
    if !pin_missing(path) {
        return pin;
    }
    entry.report.cleared_pin = Some(path.to_path_buf());
    if let Some(index) = entry
        .report
        .installations
        .iter()
        .position(|found| found.executable == path)
    {
        entry.report.installations.remove(index);
        entry.evidence.remove(index);
    }
    None
}

fn select(
    search: &Search<'_>,
    checked: &mut InspectedHarness,
    pin: Option<&Path>,
) -> Result<LaunchPlan, Unavailable> {
    let report = &mut checked.report;
    let harness = report.harness;
    let fallback = match report.without_installation {
        Readiness::NotChecked => Unavailable::Skipped,
        _ if pin.is_some() => Unavailable::InvalidPin,
        _ => Unavailable::Missing,
    };
    report.without_installation = fallback.readiness(harness);
    let mut selected = None;
    for (index, (installation, evidence)) in report
        .installations
        .iter_mut()
        .zip(&checked.evidence)
        .enumerate()
    {
        let outcome = plan(harness, installation, evidence, || {
            search
                .launch_variables(harness, &installation.executable)
                .ok()
        });
        installation.readiness = match &outcome {
            Ok(_) => Readiness::Ready,
            Err(unavailable) => unavailable.readiness(harness),
        };
        let use_candidate = match pin {
            Some(path) => installation.executable == path,
            None => selected.as_ref().is_none_or(
                |(_, first): &(usize, Result<LaunchPlan, Unavailable>)| {
                    first.is_err() && outcome.is_ok()
                },
            ),
        };
        if use_candidate {
            selected = Some((index, outcome));
        }
    }
    let Some((index, outcome)) = selected else {
        return Err(fallback);
    };
    report.selected = Some(index);
    outcome
}

fn plan(
    harness: Harness,
    installation: &Installation,
    evidence: &InstallationEvidence,
    variables: impl FnOnce() -> Option<Vec<(OsString, OsString)>>,
) -> Result<LaunchPlan, Unavailable> {
    if let VersionState::UpdateNeeded { version, .. } = &installation.version {
        return Err(
            if harness == Harness::Codex && crate::harness_version::codex_floor_prerelease(version)
            {
                Unavailable::CodexFloorPrerelease
            } else {
                Unavailable::Launch(LaunchFailure::UpdateNeeded)
            },
        );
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
    if !evidence.identity.matches(&installation.executable) {
        return Err(Unavailable::Launch(LaunchFailure::ExecutableChanged));
    }
    let variables = variables().ok_or(Unavailable::InvalidPath)?;
    Ok(LaunchPlan::new(
        installation.executable.clone(),
        evidence.identity.clone(),
        variables,
    ))
}

fn observe(checked: &InspectedHarness) -> Option<Observation> {
    let report = &checked.report;
    if let Some(index) = report.selected {
        let installation = report.installations.get(index)?;
        let evidence = checked.evidence.get(index)?;
        let login = matches!(
            installation.login,
            LoginState::SignedIn { .. } | LoginState::NotSignedIn
        )
        .then_some(installation.login);
        Some(Observation::Found {
            path: installation.executable.clone(),
            identity: evidence.identity.clone(),
            login,
        })
    } else {
        matches!(report.readiness(), Readiness::NotInstalled).then_some(Observation::Missing)
    }
}

#[cfg(test)]
mod tests;
