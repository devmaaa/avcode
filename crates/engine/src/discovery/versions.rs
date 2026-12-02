//! Retain validated versions only while the corresponding launch file is the same.

use std::collections::BTreeMap;
use std::path::PathBuf;

use avcode_discovery::{ExecutableIdentity, InspectedHarness};
use avcode_events::{Harness, VersionState};

use crate::harness_version::{
    MIN_ANTIGRAVITY_VERSION, MIN_CLAUDE_VERSION, MIN_CODEX_VERSION, supported, supported_codex,
};

#[derive(Debug, Default)]
pub(super) struct Versions([BTreeMap<PathBuf, (ExecutableIdentity, String)>; 3]);

impl Versions {
    pub(super) fn reconcile(&self, inspected: &mut [InspectedHarness; 3]) -> Self {
        Self(std::array::from_fn(|index| {
            let entry = &mut inspected[index];
            entry
                .report
                .installations
                .iter_mut()
                .zip(&entry.evidence)
                .filter_map(|(installation, evidence)| {
                    if evidence.launch_failure.is_some() {
                        return None;
                    }
                    let key = &installation.executable;
                    let version = if let VersionState::Known { version } = &installation.version {
                        version.clone()
                    } else {
                        let (identity, known) = self.0[index].get(key)?;
                        if *identity != evidence.identity {
                            return None;
                        }
                        installation.version = VersionState::Known {
                            version: known.clone(),
                        };
                        known.clone()
                    };
                    Some((key.clone(), (evidence.identity.clone(), version)))
                })
                .collect()
        }))
    }
}

pub(super) fn check_floors(inspected: &mut [InspectedHarness; 3]) {
    for entry in inspected {
        for installation in &mut entry.report.installations {
            let (minimum, check): (&str, fn(&str) -> Option<bool>) = match entry.report.harness {
                Harness::ClaudeCode => (MIN_CLAUDE_VERSION, |version| {
                    supported(version, MIN_CLAUDE_VERSION)
                }),
                Harness::Codex => (MIN_CODEX_VERSION, supported_codex),
                Harness::Antigravity => (MIN_ANTIGRAVITY_VERSION, |version| {
                    supported(version, MIN_ANTIGRAVITY_VERSION)
                }),
                _ => continue,
            };
            let VersionState::Known { version } = &installation.version else {
                if entry.report.harness == Harness::ClaudeCode {
                    log::debug!("Claude Code: discovery could not parse the installed version");
                }
                continue;
            };
            match check(version) {
                Some(false) => {
                    installation.version = VersionState::UpdateNeeded {
                        version: version.clone(),
                        minimum: minimum.to_owned(),
                    }
                }
                None => log::debug!("discovery could not compare the installed harness version"),
                Some(true) => {}
            }
        }
    }
}
