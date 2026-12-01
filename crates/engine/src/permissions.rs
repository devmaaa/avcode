//! Permission requests waiting for an answer during one turn.

mod grants;

use avcode_events::{
    PermissionId, PermissionMode, PermissionOption, PermissionOptionKind, PermissionOutcome,
    PermissionResolver, RejectionKind, ThreadEvent, ToolKind,
};
use tokio::sync::oneshot;

use crate::driver::{PermissionDetails, PermissionRequest};
use crate::permission_policy::{Decision, decide};
use crate::thread_log::LogError;
use crate::thread_log::recording::ThreadLogRecorder;
use crate::thread_mode::{ThreadMode, known};

pub(crate) use grants::ThreadGrants;

#[derive(Default)]
pub(crate) struct PendingPermissions(Vec<PendingPermission>);

struct PendingPermission {
    id: PermissionId,
    options: Vec<PermissionOption>,
    key: Option<String>,
    reply: oneshot::Sender<PermissionOutcome>,
    details: PermissionDetails,
}

impl PendingPermissions {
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
        // The sequence number keeps the permission id unique across restarts.
        let id = PermissionId::new(format!("p{}", log.next_seq()));
        let request = ThreadEvent::PermissionRequest {
            target: details.target.clone(),
            id: id.clone(),
            tool_call,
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
        };
        let answer = if cancelling {
            Some((PermissionOutcome::Cancelled, PermissionResolver::Person))
        } else {
            pending.decision(mode)
        };
        if let Some((outcome, by)) = answer {
            log.record_batch(vec![request, pending.resolution(&outcome, by)])
                .await?;
            let _ = pending.reply.send(outcome);
        } else {
            log.record(request).await?;
            self.0.push(pending);
        }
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
            if let Some((outcome, by)) = pending.decision(mode) {
                events.push(pending.resolution(&outcome, by));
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
        let grant = match &outcome {
            PermissionOutcome::Selected { option } => {
                let Some(offered) = pending.options.iter().find(|offered| &offered.id == option)
                else {
                    log.reject(
                        RejectionKind::PermissionNotWaiting,
                        "that option was not offered",
                    )
                    .await;
                    return Ok(());
                };
                if refuses(&pending.details, mode)
                    && offered.kind != PermissionOptionKind::RejectOnce
                {
                    log.reject(
                        RejectionKind::PermissionNotWaiting,
                        "the current permission mode does not allow this option",
                    )
                    .await;
                    return Ok(());
                }
                pending
                    .details
                    .grant
                    .as_ref()
                    .filter(|_| offered.kind == PermissionOptionKind::AllowAlways)
                    .cloned()
            }
            PermissionOutcome::Cancelled | PermissionOutcome::Unknown => None,
        };
        self.0
            .remove(index)
            .resolve(log, outcome, PermissionResolver::Person)
            .await?;
        if let Some(grant) = grant {
            mode.grants.insert(grant);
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

fn refuses(details: &PermissionDetails, mode: &ThreadMode) -> bool {
    decide(
        mode.effective().min(mode.limit()),
        details.kind,
        false,
        details.engine_decides,
    ) == Decision::Refuse
}

impl PendingPermission {
    fn decision(&self, thread: &ThreadMode) -> Option<(PermissionOutcome, PermissionResolver)> {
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
            Decision::Ask
                if mode != PermissionMode::ReadOnly
                    && thread.grants.contains(self.details.grant.as_deref()) =>
            {
                (PermissionOptionKind::AllowOnce, PermissionResolver::Grant)
            }
            Decision::Ask => return None,
        };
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
    ) -> Result<(), LogError> {
        log.record(self.resolution(&outcome, by)).await?;
        let _ = self.reply.send(outcome);
        Ok(())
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
mod tests {
    use super::*;
    use avcode_events::PermissionOptionId;
    use tokio::sync::watch;

    #[test]
    fn accept_edits_defers_when_only_a_refusal_is_offered() {
        let session = crate::scripted::ScriptedSession::new(crate::Script::new(), 1.0);
        let mode = ThreadMode::new(
            watch::Sender::new(PermissionMode::AcceptEdits),
            Vec::new(),
            watch::Sender::new(()),
            crate::thread_folder::ThreadFolder::Scripted,
            &[],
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
            details: PermissionDetails {
                kind: ToolKind::Edit,
                paths: vec!["note.txt".into()],
                engine_decides: true,
                ..Default::default()
            },
        };
        assert!(pending.decision(&mode).is_none());
    }
}
