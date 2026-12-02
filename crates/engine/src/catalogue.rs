//! The engine's harness catalogues: one owner for what each harness reported
//! about its models and reasoning levels.
//!
//! Drivers report through a [`Reporter`] handed to them when their session
//! opens; the engine task applies each report here, saves catalogues of
//! installed harnesses and publishes changes. A catalogue for an installed
//! harness holds only what that harness reported. It is dropped when
//! discovery finds a different release of the harness.

mod bounds;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};

use avcode_events::{
    CatalogueInstallation, CatalogueKey, DiscoveryResult, DriverSpec, Harness, HarnessCatalogue,
    Readiness,
};
use tokio::sync::mpsc;

use crate::thread_log::recording::now_ms;

#[cfg(all(test, unix))]
pub(crate) use bounds::MAX_MODELS;
pub(crate) use bounds::{bound, level_label, valid_id};

/// Every catalogue the engine knows, and the releases discovery last found.
#[derive(Debug, Default)]
pub(crate) struct Catalogues {
    entries: HashMap<CatalogueKey, HarnessCatalogue>,
    versions: HashMap<Harness, String>,
    partial: HashSet<CatalogueKey>,
}

impl Catalogues {
    /// Starts from saved catalogues and the prepared ones, which are never saved.
    pub(crate) fn new(saved: Vec<HarnessCatalogue>, prepared: Vec<HarnessCatalogue>) -> Self {
        let mut catalogues = Self::default();
        for catalogue in saved.into_iter().chain(prepared) {
            catalogues.entries.insert(catalogue.key, bound(catalogue));
        }
        catalogues
    }

    pub(crate) fn get(&self, key: &CatalogueKey) -> Option<&HarnessCatalogue> {
        self.entries.get(key).filter(|entry| !entry.stale)
    }

    /// Every catalogue, in a stable order.
    pub(crate) fn list(&self) -> Vec<HarnessCatalogue> {
        let mut list: Vec<_> = self.entries.values().cloned().collect();
        list.sort_by_key(|catalogue| order(&catalogue.key));
        list
    }

    /// Applies a report and returns the catalogue to save and publish when
    /// it changed anything but its time.
    pub(crate) fn apply(&mut self, report: HarnessCatalogue) -> Option<HarnessCatalogue> {
        self.apply_report(report, true)
    }

    pub(crate) fn apply_report(
        &mut self,
        report: HarnessCatalogue,
        complete: bool,
    ) -> Option<HarnessCatalogue> {
        if report.key == CatalogueKey::Unknown {
            return None;
        }
        let report = bound(report);
        let key = report.key;
        if !complete
            && self.entries.get(&key).is_some_and(|known| {
                known.harness_version == report.harness_version
                    && !known.stale
                    && (!self.partial.contains(&key) || known.models.len() > report.models.len())
            })
        {
            return None;
        }
        let became_complete = if complete {
            self.partial.remove(&key)
        } else {
            self.partial.insert(key);
            false
        };
        let unchanged = self.entries.get(&report.key).is_some_and(|known| {
            HarnessCatalogue {
                reported_at_ms: report.reported_at_ms,
                ..known.clone()
            } == report
        });
        if unchanged && !became_complete {
            return None;
        }
        self.entries.insert(report.key, report.clone());
        Some(report)
    }

    /// Records the releases a discovery run found and drops each saved
    /// catalogue that a different release reported. Returns the emptied
    /// catalogues to publish.
    pub(crate) fn discovered(
        &mut self,
        result: &DiscoveryResult,
        changed: &[Harness],
        installation: impl Fn(Harness) -> Option<CatalogueInstallation>,
    ) -> Vec<HarnessCatalogue> {
        let DiscoveryResult::Completed { harnesses, .. } = result else {
            return Vec::new();
        };
        let mut emptied = Vec::new();
        for found in harnesses {
            if matches!(found.readiness(), Readiness::NotChecked) {
                continue;
            }
            let version = found
                .preferred()
                .and_then(|installation| installation.version.release());
            let key = CatalogueKey::Harness {
                harness: found.harness,
            };
            let saved = self.entries.get(&key);
            let changed_release = version.is_some()
                && saved.is_some_and(|saved| {
                    !saved.stale && saved.harness_version.as_deref() != version
                });
            let changed_file_or_login = saved
                .and_then(|saved| saved.installation.as_ref())
                .is_some_and(|old| {
                    matches!(found.readiness(), Readiness::NotInstalled)
                        || installation(found.harness)
                            .is_some_and(|current| current.changed_from(old))
                });
            if changed.contains(&found.harness) || changed_release || changed_file_or_login {
                let stale = HarnessCatalogue {
                    stale: true,
                    ..HarnessCatalogue::empty(key)
                };
                self.entries.insert(key, stale.clone());
                self.partial.remove(&key);
                emptied.push(stale);
            }
            if let Some(version) = version {
                self.versions.insert(found.harness, version.to_owned());
            } else {
                self.versions.remove(&found.harness);
            }
        }
        emptied
    }

    /// The release discovery last found for a harness.
    pub(crate) fn version(&self, harness: Harness) -> Option<&str> {
        self.versions.get(&harness).map(String::as_str)
    }

    /// Whether a driver should ask its harness for the catalogue: the
    /// release is known and no catalogue from that release is held.
    pub(crate) fn wanted(&self, key: &CatalogueKey, version: Option<&str>) -> bool {
        version.is_some()
            && (self.partial.contains(key)
                || self
                    .get(key)
                    .is_none_or(|known| known.harness_version.as_deref() != version))
    }
}

/// The catalogue a thread on this driver chooses from. A delegated thread on
/// prepared data uses the prepared catalogue of the harness it stands in for.
pub(crate) fn key_for(driver: &DriverSpec, delegated: Option<Harness>) -> CatalogueKey {
    match (driver, delegated) {
        (DriverSpec::Claude, _) => CatalogueKey::Harness {
            harness: Harness::ClaudeCode,
        },
        (DriverSpec::Codex, _) => CatalogueKey::Harness {
            harness: Harness::Codex,
        },
        (DriverSpec::Antigravity, _) => CatalogueKey::Harness {
            harness: Harness::Antigravity,
        },
        (DriverSpec::Scripted { .. }, Some(harness)) => CatalogueKey::Prepared { harness },
        (DriverSpec::Scripted { .. }, None) => CatalogueKey::Scripted,
        (DriverSpec::Unknown, _) => CatalogueKey::Unknown,
    }
}

fn order(key: &CatalogueKey) -> (u8, u8) {
    let harness = |harness: &Harness| match harness {
        Harness::ClaudeCode => 0,
        Harness::Codex => 1,
        Harness::Antigravity => 2,
        Harness::Unknown => 3,
    };
    match key {
        CatalogueKey::Harness { harness: which } => (0, harness(which)),
        CatalogueKey::Prepared { harness: which } => (1, harness(which)),
        CatalogueKey::Scripted => (2, 0),
        CatalogueKey::Unknown => (3, 0),
    }
}

/// A driver's way to report its harness's catalogue to the engine.
#[derive(Clone, Debug)]
pub(crate) struct Reporter {
    key: CatalogueKey,
    version: Option<String>,
    wanted: bool,
    sender: mpsc::UnboundedSender<Report>,
    known: Option<HarnessCatalogue>,
    installation: Option<(CatalogueInstallation, u64)>,
}

impl Reporter {
    pub(crate) fn new(
        key: CatalogueKey,
        version: Option<String>,
        wanted: bool,
        sender: mpsc::UnboundedSender<Report>,
    ) -> Self {
        Self {
            key,
            version,
            wanted,
            sender,
            known: None,
            installation: None,
        }
    }

    /// Whether the engine asks the driver to request the catalogue when the
    /// harness does not volunteer it.
    pub(crate) fn wanted(&self) -> bool {
        self.wanted
    }

    /// Sends what the harness reported. The key, release and time are the
    /// engine's, whatever the driver filled in.
    pub(crate) fn report(&self, catalogue: HarnessCatalogue) {
        self.report_scan(catalogue, true);
    }

    pub(crate) fn with_installation(
        mut self,
        installation: Option<(CatalogueInstallation, u64)>,
    ) -> Self {
        self.installation = installation;
        self
    }

    pub(crate) fn with_known(mut self, catalogue: Option<&HarnessCatalogue>) -> Self {
        self.known = catalogue
            .filter(|entry| entry.harness_version == self.version)
            .cloned();
        self
    }

    pub(crate) fn known(&self) -> Option<&HarnessCatalogue> {
        self.known.as_ref()
    }

    pub(crate) fn report_scan(&self, mut catalogue: HarnessCatalogue, complete: bool) {
        catalogue.key = self.key;
        catalogue.harness_version.clone_from(&self.version);
        catalogue.reported_at_ms = now_ms();
        catalogue.installation = self.installation.as_ref().map(|(stamp, _)| stamp.clone());
        catalogue.stale = false;
        // A closed engine has nobody left to tell.
        let _ = self.sender.send(Report {
            catalogue,
            complete,
            discovery_generation: self
                .installation
                .as_ref()
                .map(|(_, generation)| *generation),
        });
    }
}

pub(crate) struct Report {
    pub(crate) catalogue: HarnessCatalogue,
    pub(crate) complete: bool,
    pub(crate) discovery_generation: Option<u64>,
}
