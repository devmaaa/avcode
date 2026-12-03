//! Permission requests waiting for an answer during one turn.

#[cfg(test)]
pub(crate) mod grants;

use avcode_events::{
    MAX_WAITING_PERMISSIONS, PermissionDescription, PermissionId, PermissionMode, PermissionOption,
    PermissionOptionId, PermissionOptionKind, PermissionOutcome, PermissionResolver,
    PermissionTarget, RejectionKind, Seq, ThreadEvent, ToolCallId, ToolKind,
};
use tokio::sync::oneshot;

use crate::driver::permission_review::{Change, Described};
use crate::driver::{PermissionDetails, PermissionRequest};
use crate::permission_policy::{Decision, decide};
use crate::thread_log::LogError;
use crate::thread_log::recording::ThreadLogRecorder;
use crate::thread_mode::{ThreadMode, known};

#[derive(Default)]
pub(crate) struct PendingPermissions(Vec<PendingPermission>);

struct PendingPermission {
    id: PermissionId,
    options: Vec<PermissionOption>,
    key: Option<String>,
    reply: oneshot::Sender<PermissionOutcome>,
    details: PermissionDetails,
    fallback_refusal: Option<PermissionOptionId>,
}

impl PendingPermissions {
    pub(crate) fn is_waiting(&self) -> bool {
        !self.0.is_empty()
    }

    pub(crate) async fn ask(
        &mut self,
        log: &mut ThreadLogRecorder,
        request: PermissionRequest,
        mode: &ThreadMode,
        cancelling: bool,
    ) -> Result<(), LogError> {
        let PermissionRequest {
            tool_call,
            mut options,
            reply,
            key,
            mut details,
        } = request;
        details.grant = details.grant.filter(|name| !name.is_empty());
        options.retain(|option| match option.kind {
            PermissionOptionKind::AllowAlways => details.grant.is_some(),
            PermissionOptionKind::AllowOnce | PermissionOptionKind::RejectOnce => true,
            _ => false,
        });
        let fallback_refusal = add_refusal(&mut options);
        if !description_allows(&details) {
            details.grant = None;
            options.retain(|option| option.kind != PermissionOptionKind::AllowAlways);
        }
        // The sequence number keeps the permission id unique across restarts.
        let id = PermissionId::new(format!("p{}", log.next_seq()));
        let request = ThreadEvent::PermissionRequest {
            target: details.target.clone(),
            id: id.clone(),
            tool_call: tool_call.clone(),
            options: options.clone(),
            grant: details.grant.clone(),
            subagent: details.subagent.clone(),
        };
        let pending = PendingPermission {
            id,
            options,
            reply,
            key,
            details,
            fallback_refusal,
        };
        let answer = if cancelling || pending.options.is_empty() {
            Some((PermissionOutcome::Cancelled, PermissionResolver::Person))
        } else {
            pending.decision(log, mode).await?
        };
        if answer.is_none() && self.0.len() >= MAX_WAITING_PERMISSIONS {
            return decline_at_limit(log, pending, tool_call).await;
        }
        if let Some((outcome, by)) = answer {
            log.record_batch(vec![request, pending.resolution(&outcome, by)])
                .await?;
            let outcome = pending.wire_outcome(outcome);
            let _ = pending.reply.send(outcome);
        } else {
            log.record(request).await?;
            self.0.push(pending);
        }
        Ok(())
    }

    pub(crate) async fn change(
        &mut self,
        log: &mut ThreadLogRecorder,
        change: Change,
        stopping: bool,
    ) -> Result<(), LogError> {
        match change {
            Change::Withdraw(key) => self.withdraw(log, &key).await,
            Change::Describe(review) => self.describe_waiting(log, *review, stopping).await,
        }
    }

    /// Save a new review and retire the stale controls in one batch. The
    /// original reply stays with this callback. A decision that won the
    /// race removes the pending request before this output can describe it.
    async fn describe_waiting(
        &mut self,
        log: &mut ThreadLogRecorder,
        review: Described,
        stopping: bool,
    ) -> Result<(), LogError> {
        if stopping {
            return Ok(());
        }
        let Some(pending) = self.0.iter_mut().find(|pending| {
            pending.key.as_deref() == Some(&review.key) && !description_allows(&pending.details)
        }) else {
            return Ok(());
        };
        let details = PermissionDetails {
            grant: None,
            engine_decides: false,
            ..review.details
        };
        if !description_allows(&details) || details.subagent != pending.details.subagent {
            return Ok(());
        }
        let id = PermissionId::new(format!("p{}", log.next_seq().next()));
        let retired = pending.resolution(&PermissionOutcome::Cancelled, PermissionResolver::Person);
        let request = ThreadEvent::PermissionRequest {
            target: details.target.clone(),
            id: id.clone(),
            tool_call: review.tool_call,
            options: pending.options.clone(),
            grant: None,
            subagent: details.subagent.clone(),
        };
        log.record_batch(vec![retired, request]).await?;
        pending.id = id;
        pending.details = details;
        Ok(())
    }

    pub(crate) async fn apply_policy(
        &mut self,
        log: &mut ThreadLogRecorder,
        mode: &ThreadMode,
        change: Option<ThreadEvent>,
    ) -> Result<(), LogError> {
        let mut waiting = Vec::new();
        let mut events: Vec<_> = change.into_iter().collect();
        let mut replies = Vec::new();
        for pending in std::mem::take(&mut self.0) {
            if let Some((outcome, by)) = pending.decision(log, mode).await?
                && !(log.permission_edit_changed(&pending.id) && pending.grants(&outcome))
            {
                events.push(pending.resolution(&outcome, by));
                let outcome = pending.wire_outcome(outcome);
                replies.push((pending.reply, outcome));
            } else {
                waiting.push(pending);
            }
        }
        self.0 = waiting;
        if !events.is_empty() {
            log.record_batch(events).await?;
            for (reply, outcome) in replies {
                let _ = reply.send(outcome);
            }
        }
        Ok(())
    }

    pub(crate) async fn answer(
        &mut self,
        log: &mut ThreadLogRecorder,
        id: &PermissionId,
        outcome: PermissionOutcome,
        reviewed_through: Option<Seq>,
        mode: &mut ThreadMode,
    ) -> Result<(), LogError> {
        let Some(index) = self.0.iter().position(|pending| &pending.id == id) else {
            log.reject(
                RejectionKind::PermissionNotWaiting,
                "no such permission request is waiting",
            )
            .await;
            return Ok(());
        };
        let pending = &self.0[index];
        if let PermissionOutcome::Selected { option } = &outcome {
            let Some(offered) = pending.options.iter().find(|offered| &offered.id == option) else {
                log.reject(
                    RejectionKind::PermissionNotWaiting,
                    "that option was not offered",
                )
                .await;
                return Ok(());
            };
            let refusal = matches!(
                offered.kind,
                PermissionOptionKind::RejectOnce | PermissionOptionKind::RejectAlways
            );
            if !refusal && !description_allows(&pending.details) {
                log.reject(
                    RejectionKind::PermissionReviewChanged,
                    "the harness did not describe the permission request",
                )
                .await;
                return Ok(());
            }
            if !refusal && refuses(&pending.details, mode) {
                log.reject(
                    RejectionKind::PermissionNotWaiting,
                    "the current permission mode does not allow this option",
                )
                .await;
                return Ok(());
            }
            let granting = offered.kind == PermissionOptionKind::AllowAlways;
            if !refusal && !log.permission_review_current(id, reviewed_through, granting) {
                log.reject(
                    RejectionKind::PermissionReviewChanged,
                    "the permission request changed after it was reviewed",
                )
                .await;
                return Ok(());
            }
        }
        let delivered = self
            .0
            .remove(index)
            .resolve(log, outcome, PermissionResolver::Person)
            .await?;
        if !delivered {
            log.record(ThreadEvent::EngineNotice {
                text: format!(
                    "Permission answer {} was saved but could not reach the harness. The harness may still be waiting.",
                    id.0
                ),
            })
            .await?;
        }
        Ok(())
    }

    pub(crate) async fn withdraw(
        &mut self,
        log: &mut ThreadLogRecorder,
        key: &str,
    ) -> Result<(), LogError> {
        if let Some(index) = self
            .0
            .iter()
            .position(|pending| pending.key.as_deref() == Some(key))
        {
            self.0
                .remove(index)
                .resolve(
                    log,
                    PermissionOutcome::Cancelled,
                    PermissionResolver::Person,
                )
                .await?;
        }
        Ok(())
    }

    pub(crate) async fn cancel(&mut self, log: &mut ThreadLogRecorder) -> Result<(), LogError> {
        for pending in std::mem::take(&mut self.0) {
            pending
                .resolve(
                    log,
                    PermissionOutcome::Cancelled,
                    PermissionResolver::Person,
                )
                .await?;
        }
        Ok(())
    }
}

/// Refuses a request that would wait past [`MAX_WAITING_PERMISSIONS`]: the
/// log keeps one entry for it, and its own reply gets the harness's refusing
/// answer (the offered one-time refusal, else a cancellation, which every
/// driver sends as a refusal). Nothing is ever allowed here.
async fn decline_at_limit(
    log: &mut ThreadLogRecorder,
    pending: PendingPermission,
    tool_call: ToolCallId,
) -> Result<(), LogError> {
    let refusal = pending
        .options
        .iter()
        .find(|option| option.kind == PermissionOptionKind::RejectOnce)
        .map_or(PermissionOutcome::Cancelled, |option| {
            PermissionOutcome::Selected {
                option: option.id.clone(),
            }
        });
    log.record(ThreadEvent::PermissionDeclinedAtLimit {
        tool_call,
        subagent: pending.details.subagent.clone(),
    })
    .await?;
    let refusal = pending.wire_outcome(refusal);
    let _ = pending.reply.send(refusal);
    Ok(())
}

fn refuses(details: &PermissionDetails, mode: &ThreadMode) -> bool {
    decide(
        mode.effective().min(mode.limit()),
        details.kind,
        false,
        details.engine_decides,
    ) == Decision::Refuse
}

fn add_refusal(options: &mut Vec<PermissionOption>) -> Option<PermissionOptionId> {
    if options.is_empty()
        || options
            .iter()
            .any(|option| option.kind == PermissionOptionKind::RejectOnce)
    {
        return None;
    }
    let id = (0..=options.len())
        .map(|suffix| PermissionOptionId::new(format!("avcode:refuse:{suffix}")))
        .find(|id| !options.iter().any(|option| option.id == *id))?;
    options.push(PermissionOption {
        id: id.clone(),
        label: "Refuse".into(),
        kind: PermissionOptionKind::RejectOnce,
    });
    Some(id)
}

fn description_allows(details: &PermissionDetails) -> bool {
    match &details.target {
        Some(PermissionTarget::Review { description, .. }) => {
            matches!(
                description,
                PermissionDescription::Described { .. } | PermissionDescription::Prepared
            )
        }
        _ => details.kind == ToolKind::Delegate,
    }
}

impl PendingPermission {
    fn wire_outcome(&self, outcome: PermissionOutcome) -> PermissionOutcome {
        if matches!(&outcome, PermissionOutcome::Selected { option } if self.fallback_refusal.as_ref() == Some(option))
        {
            PermissionOutcome::Cancelled
        } else {
            outcome
        }
    }

    fn grants(&self, outcome: &PermissionOutcome) -> bool {
        matches!(outcome, PermissionOutcome::Selected { option } if self.options.iter()
            .any(|offered| offered.id == *option && offered.kind == PermissionOptionKind::AllowOnce))
    }

    async fn decision(
        &self,
        log: &ThreadLogRecorder,
        thread: &ThreadMode,
    ) -> Result<Option<(PermissionOutcome, PermissionResolver)>, LogError> {
        let grant = match &self.details.grant {
            Some(grant) if self.decision_without_grant(thread, false).is_none() => {
                log.has_grant(grant).await?
            }
            _ => false,
        };
        Ok(self.decision_without_grant(thread, grant))
    }

    fn decision_without_grant(
        &self,
        thread: &ThreadMode,
        has_grant: bool,
    ) -> Option<(PermissionOutcome, PermissionResolver)> {
        let mode = known(thread.effective().min(thread.limit()));
        let kind = self.details.kind;
        let engine_decides = self.details.engine_decides;
        let inside = mode == PermissionMode::AcceptEdits
            && decide(mode, kind, true, engine_decides) == Decision::AllowOnce
            && (kind != ToolKind::Move || self.details.paths.len() >= 2)
            && thread.folder.contains(&self.details.paths);
        let (option, by) = match decide(mode, kind, inside, engine_decides) {
            Decision::AllowOnce => (PermissionOptionKind::AllowOnce, PermissionResolver::Mode),
            Decision::Refuse => (PermissionOptionKind::RejectOnce, PermissionResolver::Mode),
            Decision::Ask if mode != PermissionMode::ReadOnly && has_grant => {
                (PermissionOptionKind::AllowOnce, PermissionResolver::Grant)
            }
            Decision::Ask => return None,
        };
        if option == PermissionOptionKind::AllowOnce && !description_allows(&self.details) {
            return None;
        }
        let offered = self.options.iter().find(|offered| offered.kind == option)?;
        Some((
            PermissionOutcome::Selected {
                option: offered.id.clone(),
            },
            by,
        ))
    }

    async fn resolve(
        self,
        log: &mut ThreadLogRecorder,
        outcome: PermissionOutcome,
        by: PermissionResolver,
    ) -> Result<bool, LogError> {
        log.record(self.resolution(&outcome, by)).await?;
        let outcome = self.wire_outcome(outcome);
        Ok(self.reply.send(outcome).is_ok())
    }

    fn resolution(&self, outcome: &PermissionOutcome, by: PermissionResolver) -> ThreadEvent {
        ThreadEvent::PermissionResolved {
            id: self.id.clone(),
            outcome: outcome.clone(),
            by,
        }
    }
}

#[cfg(test)]
mod limit_tests;
#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use avcode_events::{
        DriverSpec, PermissionOptionId, ThreadId, ThreadInfo, ToolCallId, ToolCallUpdate,
    };
    use avcode_storage::ThreadRecord;
    use tokio::sync::watch;

    use crate::thread_log::MemoryStore;
    use crate::thread_store::{StorageConfig, ThreadStore};

    #[tokio::test]
    async fn both_refusals_work_after_the_reviewed_call_changes() {
        for kind in [
            PermissionOptionKind::RejectOnce,
            PermissionOptionKind::RejectAlways,
        ] {
            let (events, _consumer) = crate::event_delivery::channel();
            let (store, _, _storage) =
                ThreadStore::start(StorageConfig::Memory(Arc::new(MemoryStore)), events.clone())
                    .unwrap();
            let thread = ThreadId::new("t");
            store
                .create(
                    ThreadRecord {
                        info: ThreadInfo {
                            id: thread.clone(),
                            driver: DriverSpec::Unknown,
                            parent: None,
                        },
                        harness_session_id: None,
                        title: "Test thread".into(),
                        model: None,
                        working_directory: None,
                        permission_mode: PermissionMode::Ask,
                        created_at_ms: 0,
                        updated_at_ms: 0,
                        projection: Default::default(),
                    },
                    Vec::new(),
                    None,
                )
                .await
                .unwrap();
            let mut log = ThreadLogRecorder::new(thread, store, None, events);
            let id = PermissionId::new("p1");
            let call = ToolCallId::new("call");
            let option = PermissionOption {
                id: PermissionOptionId::new("deny"),
                label: "Deny".into(),
                kind,
            };
            log.record(ThreadEvent::PermissionRequest {
                tool_call: call.clone(),
                id: id.clone(),
                options: vec![option.clone()],
                target: None,
                grant: None,
                subagent: None,
            })
            .await
            .unwrap();
            let mut update = ToolCallUpdate::new(call);
            update.title = Some("Changed".into());
            log.record(ThreadEvent::ToolCallUpdate(update))
                .await
                .unwrap();
            assert!(!log.permission_review_current(&id, None, false));
            let (sender, mut received) = oneshot::channel();
            let mut pending = PendingPermissions(vec![PendingPermission {
                id: id.clone(),
                options: vec![option.clone()],
                key: None,
                reply: sender,
                details: PermissionDetails::default(),
                fallback_refusal: None,
            }]);
            let session = crate::scripted::ScriptedSession::new(crate::Script::new(), 1.);
            let mut mode = ThreadMode::new(
                watch::Sender::new(PermissionMode::Ask),
                Vec::new(),
                watch::Sender::new(()),
                crate::thread_folder::ThreadFolder::Scripted,
                None,
                crate::thread_mode::SessionModes::read(&session),
            );
            let refusal = PermissionOutcome::Selected { option: option.id };
            pending
                .answer(&mut log, &id, refusal.clone(), None, &mut mode)
                .await
                .unwrap();
            assert_eq!(received.try_recv(), Ok(refusal), "{kind:?}");
            assert!(pending.0.is_empty());
        }
    }

    #[test]
    fn accept_edits_defers_when_only_a_refusal_is_offered() {
        let session = crate::scripted::ScriptedSession::new(crate::Script::new(), 1.0);
        let mode = ThreadMode::new(
            watch::Sender::new(PermissionMode::AcceptEdits),
            Vec::new(),
            watch::Sender::new(()),
            crate::thread_folder::ThreadFolder::Scripted,
            None,
            crate::thread_mode::SessionModes::read(&session),
        );
        let pending = PendingPermission {
            id: PermissionId::new("p1"),
            options: vec![PermissionOption {
                id: PermissionOptionId::new("no"),
                label: "Reject".into(),
                kind: PermissionOptionKind::RejectOnce,
            }],
            key: None,
            reply: oneshot::channel().0,
            fallback_refusal: None,
            details: PermissionDetails {
                kind: ToolKind::Edit,
                paths: vec!["note.txt".into()],
                engine_decides: true,
                ..Default::default()
            },
        };
        assert!(pending.decision_without_grant(&mode, false).is_none());
    }
}
