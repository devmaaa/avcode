//! The app's copy of the engine's harness catalogues: asked for once at
//! start, then kept current by every change the engine announces. The
//! window is its one owner.

use std::collections::HashMap;

use avcode_events::{CatalogueKey, DriverSpec, Harness, HarnessCatalogue};

#[derive(Debug, Default)]
pub(crate) struct Catalogues {
    entries: HashMap<CatalogueKey, HarnessCatalogue>,
}

impl Catalogues {
    /// The engine's answer to the list command: every catalogue it holds.
    pub(crate) fn replace(&mut self, catalogues: Vec<HarnessCatalogue>) {
        self.entries = catalogues
            .into_iter()
            .map(|catalogue| (catalogue.key, catalogue))
            .collect();
    }

    /// A catalogue reported anew, or emptied because it stopped applying.
    /// Returns whether anything changed.
    pub(crate) fn changed(&mut self, catalogue: HarnessCatalogue) -> bool {
        if self.entries.get(&catalogue.key) == Some(&catalogue) {
            return false;
        }
        self.entries.insert(catalogue.key, catalogue);
        true
    }

    pub(crate) fn stale(&self, key: &CatalogueKey) -> bool {
        self.entries
            .get(key)
            .is_some_and(|catalogue| catalogue.stale)
    }

    /// The catalogue under `key`, when it lists anything.
    pub(crate) fn get(&self, key: &CatalogueKey) -> Option<&HarnessCatalogue> {
        self.entries
            .get(key)
            .filter(|catalogue| !catalogue.is_empty())
    }
}

/// The catalogue a thread uses, by the engine's rule: what its harness
/// reported; for a scripted thread standing in for a delegated harness, that
/// harness's prepared models; otherwise the scripted demo.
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

#[cfg(test)]
mod tests {
    use avcode_events::{CatalogueKey, CatalogueModel, DriverSpec, Harness, HarnessCatalogue};

    use super::{Catalogues, key_for};

    fn with_model(key: CatalogueKey) -> HarnessCatalogue {
        HarnessCatalogue {
            models: vec![CatalogueModel {
                id: "m".into(),
                label: "M".into(),
                description: None,
                reasoning_levels: None,
                default_reasoning_level: None,
            }],
            ..HarnessCatalogue::empty(key)
        }
    }

    #[test]
    fn threads_use_the_engine_s_catalogue_rule() {
        let demo = DriverSpec::Scripted { script: "x".into() };
        let cases = [
            (
                DriverSpec::Codex,
                Some(Harness::ClaudeCode),
                CatalogueKey::Harness {
                    harness: Harness::Codex,
                },
            ),
            (demo.clone(), None, CatalogueKey::Scripted),
            (
                demo,
                Some(Harness::Antigravity),
                CatalogueKey::Prepared {
                    harness: Harness::Antigravity,
                },
            ),
            (DriverSpec::Unknown, None, CatalogueKey::Unknown),
        ];
        for (driver, delegated, expected) in cases {
            assert_eq!(key_for(&driver, delegated), expected);
        }
    }

    #[test]
    fn a_change_replaces_one_catalogue_and_an_emptied_one_reads_as_absent() {
        let codex = CatalogueKey::Harness {
            harness: Harness::Codex,
        };
        let mut catalogues = Catalogues::default();
        catalogues.replace(vec![with_model(CatalogueKey::Scripted), with_model(codex)]);
        assert!(catalogues.get(&codex).is_some());
        assert!(catalogues.changed(HarnessCatalogue::empty(codex)));
        assert!(!catalogues.changed(HarnessCatalogue::empty(codex)));
        assert!(catalogues.get(&codex).is_none());
        assert!(catalogues.get(&CatalogueKey::Scripted).is_some());
        catalogues.replace(Vec::new());
        assert!(catalogues.get(&CatalogueKey::Scripted).is_none());
    }
}
