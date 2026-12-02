//! Owns the delegation capability and status projections returned to callers.

use avcode_events::{
    CatalogueKey, DelegationCapabilities, DelegationError, DelegationErrorCode as Code,
    DelegationId, DelegationSelection, DelegationState, DelegationStatus, DelegationTarget,
    DriverSpec, Harness, PermissionMode, ThreadId, TurnId,
};
use avcode_storage::{DelegationLedger, ThreadRecord};

use crate::delegation::policy::{LIMITS, assignments, capacity, error, is_running};
use crate::delegation::routes::targets;
use crate::thread_mode::known;

use super::EngineTask;

impl EngineTask {
    pub(super) fn capabilities(
        &self,
        record: &ThreadRecord,
        cohort: TurnId,
    ) -> DelegationCapabilities {
        let root = self.delegation.roots.get(&record.info.id);
        let empty = DelegationLedger::default();
        let root = root.unwrap_or(&empty);
        let ceiling = known(record.permission_mode);
        let parent = &record.info.driver;
        let routes = &self.config.delegation_routes;
        let defaults = routes.usable(parent).next().and_then(|route| {
            let harness = route.selection.harness;
            let (_, model) = self.delegation_targets(parent, harness);
            Some(DelegationSelection {
                harness,
                model: model?,
            })
        });
        let slots = capacity(
            root,
            self.delegation.roots.values(),
            cohort,
            Harness::Unknown,
        );
        let targets = [Harness::Codex, Harness::ClaudeCode, Harness::Antigravity]
            .into_iter()
            .filter_map(|harness| {
                let (models, default_model) = self.delegation_targets(parent, harness);
                let default_model = default_model?;
                let remaining =
                    capacity(root, self.delegation.roots.values(), cohort, harness).remaining();
                let permission_modes = PermissionMode::ALL
                    .into_iter()
                    .filter(|mode| ceiling > PermissionMode::ReadOnly && *mode <= ceiling)
                    .collect();
                Some(DelegationTarget {
                    harness,
                    models,
                    default_model,
                    permission_modes,
                    remaining,
                })
            })
            .collect();
        DelegationCapabilities {
            targets,
            defaults,
            permission_ceiling: ceiling,
            limits: LIMITS,
            remaining_root: slots.root,
            remaining_app: slots.app,
            remaining_cohort: slots.cohort,
            remaining_automatic_wakes: root.cohorts.iter().find(|row| row.turn == cohort).map_or(
                LIMITS.wakes_per_cohort,
                |row| {
                    if row.manual_delivery {
                        0
                    } else {
                        LIMITS.wakes_per_cohort.saturating_sub(row.automatic_wakes)
                    }
                },
            ),
        }
    }

    /// The models a parent can delegate to on a harness, and their default:
    /// the prepared catalogue of that harness, limited to launchable routes.
    pub(super) fn delegation_targets(
        &self,
        parent: &DriverSpec,
        harness: Harness,
    ) -> (Vec<String>, Option<String>) {
        let routes = &self.config.delegation_routes;
        targets(
            self.catalogues.get(&CatalogueKey::Prepared { harness }),
            |model| {
                routes
                    .find(
                        parent,
                        &DelegationSelection {
                            harness,
                            model: model.to_owned(),
                        },
                    )
                    .is_some()
            },
        )
    }

    pub(super) async fn owned_status(
        &self,
        parent: &ThreadId,
        id: &DelegationId,
    ) -> Result<DelegationStatus, DelegationError> {
        let mut status = self
            .delegation
            .roots
            .get(parent)
            .and_then(|ledger| assignments(ledger).find(|item| &item.status.id == id))
            .map(|item| item.status.clone())
            .ok_or_else(|| error(Code::NotFound))?;
        if is_running(&status.state)
            && let Some(child) = &status.child
        {
            let record = self
                .store
                .thread(child)
                .await
                .map_err(|_| error(Code::StorageUnavailable))?;
            status.effective_mode = known(record.permission_mode);
            status.pending_permissions = record.projection.pending_permissions;
        }
        if matches!(status.state, DelegationState::AwaitingPermission) {
            let record = self
                .store
                .thread(parent)
                .await
                .map_err(|_| error(Code::StorageUnavailable))?;
            let tool = &id.0;
            status.pending_permissions = record
                .projection
                .pending_permissions
                .into_iter()
                .filter(|request| &request.tool_call.0 == tool)
                .collect();
        }
        Ok(status)
    }
}
