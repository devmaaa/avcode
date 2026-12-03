//! Applies catalogue reports, saves those of installed harnesses and answers
//! the app's questions about them. The engine task is their one owner.

use avcode_events::{
    CatalogueKey, DiscoveryResult, DriverSpec, EngineEvent, Harness, HarnessCatalogue, ModelChoice,
    RejectionKind, RequestId, ThreadId,
};
use avcode_storage::ThreadRecord;

use crate::catalogue::{Report, Reporter, key_for, valid_id};

use super::{EngineTask, Rejection};

impl EngineTask {
    pub(super) async fn load_catalogues(&mut self) {
        match self.store.harness_catalogues().await {
            Ok(saved) => {
                for catalogue in saved {
                    if matches!(catalogue.key, CatalogueKey::Harness { .. }) {
                        self.catalogues.apply(catalogue);
                    }
                }
            }
            // Harnesses report again when they next start.
            Err(error) => log::warn!("could not read saved harness catalogues: {error}"),
        }
    }

    pub(super) async fn catalogue_report(&mut self, report: Report) {
        if let CatalogueKey::Harness { harness } = report.catalogue.key
            && let Some(generation) = report.discovery_generation
            && (self.discovery.catalogue_generation(harness) != Some(generation)
                || self.catalogues.version(harness).is_some_and(|version| {
                    report.catalogue.harness_version.as_deref() != Some(version)
                }))
        {
            return;
        }
        let Some(changed) = self
            .catalogues
            .apply_report(report.catalogue, report.complete)
        else {
            return;
        };
        if report.complete
            && matches!(changed.key, CatalogueKey::Harness { .. })
            && let Err(error) = self.store.save_harness_catalogue(changed.clone()).await
        {
            log::warn!("could not save a harness catalogue: {error}");
        }
        self.publish(EngineEvent::HarnessCatalogueChanged { catalogue: changed })
            .await;
    }

    pub(super) async fn catalogues_discovered(
        &mut self,
        result: &DiscoveryResult,
        stale: &[Harness],
    ) {
        for emptied in self.catalogues.discovered(result, stale, |harness| {
            self.discovery.catalogue_installation(harness)
        }) {
            if let Err(error) = self.store.save_harness_catalogue(emptied.clone()).await {
                log::warn!("could not save a stale harness catalogue: {error}");
            }
            self.publish(EngineEvent::HarnessCatalogueChanged { catalogue: emptied })
                .await;
        }
    }

    /// Records a checked choice in the thread, or rejects it.
    pub(super) async fn set_model_choice(
        &mut self,
        thread: ThreadId,
        choice: ModelChoice,
        request: Option<RequestId>,
    ) {
        match checked_choice(choice) {
            Ok(choice) => {
                let action = crate::thread_task::ThreadAction::SetModelChoice(choice);
                self.forward(thread, request, action).await;
            }
            Err(rejection) => self.reject(Some(thread), request, rejection).await,
        }
    }

    pub(super) async fn list_catalogues(&self, request: RequestId) {
        self.publish(EngineEvent::HarnessCatalogues {
            request,
            catalogues: self.catalogues.list(),
        })
        .await;
    }

    /// The reporter for a session opened for this thread. An explicitly
    /// configured executable reports under the release it declares;
    /// otherwise the release discovery found.
    pub(super) fn reporter(&self, record: &ThreadRecord, declared: Option<&str>) -> Reporter {
        let key = key_for(&record.info.driver, record.projection.delegated_harness);
        let version = match (&record.info.driver, key) {
            (DriverSpec::Scripted { .. }, _) => None,
            (_, CatalogueKey::Harness { harness }) => self.release(harness, declared),
            _ => None,
        };
        let wanted = self.catalogues.wanted(&key, version.as_deref());
        let installation = match key {
            CatalogueKey::Harness { harness } if !self.explicit(harness) => self
                .discovery
                .catalogue_installation(harness)
                .zip(self.discovery.catalogue_generation(harness)),
            _ => None,
        };
        Reporter::new(key, version, wanted, self.catalogue_reports.0.clone())
            .with_installation(installation)
            .with_known(self.catalogues.get(&key))
    }

    fn release(&self, harness: Harness, declared: Option<&str>) -> Option<String> {
        match declared {
            Some(version) => Some(version.to_owned()),
            None if self.explicit(harness) => None,
            None => self.catalogues.version(harness).map(str::to_owned),
        }
    }

    fn explicit(&self, harness: Harness) -> bool {
        match harness {
            Harness::ClaudeCode => self.config.claude.is_some(),
            Harness::Codex => self.config.codex.is_some(),
            Harness::Antigravity => self.config.antigravity.is_some(),
            Harness::Unknown => true,
        }
    }

    /// The catalogue a scripted session chooses from.
    pub(super) fn scripted_catalogue(&self, record: &ThreadRecord) -> HarnessCatalogue {
        let key = key_for(&record.info.driver, record.projection.delegated_harness);
        self.catalogues
            .get(&key)
            .cloned()
            .unwrap_or_else(|| HarnessCatalogue::empty(key))
    }
}

/// Trims each id and treats a blank one as the harness default. An id that
/// cannot be passed to a harness is refused before anything is recorded.
pub(super) fn checked_choice(choice: ModelChoice) -> Result<ModelChoice, Rejection> {
    let check = |id: Option<String>| -> Result<Option<String>, Rejection> {
        let Some(id) = id
            .map(|id| id.trim().to_owned())
            .filter(|id| !id.is_empty())
        else {
            return Ok(None);
        };
        if valid_id(&id) {
            Ok(Some(id))
        } else {
            Err(Rejection(
                RejectionKind::ModelChoiceInvalid,
                "a model or reasoning level id is too long or contains control characters".into(),
            ))
        }
    };
    Ok(ModelChoice {
        model: check(choice.model)?,
        reasoning_level: check(choice.reasoning_level)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_choice_is_trimmed_and_checked_before_it_is_recorded() {
        let choice = |model: Option<&str>, level: Option<&str>| ModelChoice {
            model: model.map(str::to_owned),
            reasoning_level: level.map(str::to_owned),
        };
        for (sent, kept) in [
            (
                choice(Some(" large "), Some("high")),
                Some(choice(Some("large"), Some("high"))),
            ),
            (choice(Some("  "), Some("")), Some(choice(None, None))),
            (choice(None, None), Some(choice(None, None))),
            (choice(Some("bad\nid"), None), None),
            (choice(None, Some(&"x".repeat(201))), None),
        ] {
            match checked_choice(sent) {
                Ok(choice) => assert_eq!(Some(choice), kept),
                Err(Rejection(kind, _)) => {
                    assert_eq!(kept, None);
                    assert_eq!(kind, RejectionKind::ModelChoiceInvalid);
                }
            }
        }
    }
}
