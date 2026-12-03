//! Tracks permission requests and their independent replies until a turn ends.

use std::collections::HashMap;

use avcode_events::PermissionOutcome;
use serde_json::Value;
use tokio::task::{AbortHandle, JoinSet};

use crate::driver::Turn;

use super::Exchange;

use super::super::approval::{Approval, Kind, mcp};
use super::super::protocol::RequestId;
use super::super::translate::McpStart;

const MAX_PERMISSIONS: usize = 32;

#[derive(Default)]
pub(super) struct Permissions {
    pending: HashMap<RequestId, Pending>,
    replies: JoinSet<(RequestId, PermissionOutcome)>,
}

struct Pending {
    task: AbortHandle,
    thread: String,
    kind: Kind,
    waiting_mcp: Option<Box<mcp::Waiting>>,
}

impl Permissions {
    pub(super) fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    pub(super) fn contains(&self, id: &RequestId) -> bool {
        self.pending.contains_key(id)
    }

    pub(super) fn is_full(&self) -> bool {
        self.pending.len() >= MAX_PERMISSIONS
    }

    pub(super) fn ask(&mut self, turn: &Turn, approval: Approval) {
        if self.pending.contains_key(&approval.id) {
            return;
        }

        let id = approval.id;
        let reply = turn.request_permission_with_details(
            approval.tool,
            approval.kind.options(approval.details.grant.is_some()),
            Some(id.key()),
            approval.details,
        );
        let handle = self.replies.spawn({
            let id = id.clone();
            async move { (id, reply.await) }
        });
        self.pending.insert(
            id,
            Pending {
                task: handle,
                thread: approval.thread,
                kind: approval.kind,
                waiting_mcp: approval.waiting_mcp,
            },
        );
    }

    pub(super) async fn next_answer(&mut self) -> Option<(RequestId, PermissionOutcome)> {
        // A withdrawal cancels only its own task. Keep polling the other answers.
        while let Some(joined) = self.replies.join_next().await {
            if let Ok(reply) = joined {
                return Some(reply);
            }
        }
        None
    }

    pub(super) fn answer(
        &mut self,
        id: &RequestId,
        outcome: &PermissionOutcome,
        thread: &str,
    ) -> Option<Value> {
        let pending = self.pending.remove(id)?;
        Some(
            if pending.thread != thread && matches!(outcome, PermissionOutcome::Cancelled) {
                pending.kind.decline(id)
            } else {
                pending.kind.answer(id, outcome)
            },
        )
    }

    pub(super) fn withdraw(&mut self, turn: &Turn, id: &RequestId, thread: &str) {
        if self
            .pending
            .get(id)
            .is_some_and(|pending| pending.thread == thread)
            && let Some(pending) = self.pending.remove(id)
        {
            pending.task.abort();
            turn.withdraw_permission(id.key());
        }
    }

    pub(super) fn close_child(&mut self, turn: &Turn, child: &str) -> Vec<Value> {
        let mut declined = Vec::new();
        self.pending.retain(|id, pending| {
            if pending.thread != child {
                return true;
            }
            pending.task.abort();
            turn.withdraw_permission(id.key());
            declined.push(pending.kind.decline(id));
            false
        });
        declined
    }

    pub(super) fn clear(&mut self, turn: &Turn, thread: &str, interrupting: bool) -> Vec<Value> {
        let mut declined = Vec::new();
        for (id, pending) in self.pending.drain() {
            pending.task.abort();
            turn.withdraw_permission(id.key());
            if interrupting || pending.thread != thread {
                declined.push(pending.kind.decline(&id));
            }
        }
        declined
    }
}

impl Exchange<'_> {
    pub(super) fn describe_waiting_mcp(&mut self, starts: Vec<McpStart>) {
        if self.cancel_deadline.is_some() {
            return;
        }
        for start in starts {
            let waiting = self
                .permissions
                .pending
                .iter_mut()
                .filter_map(|(id, pending)| {
                    let waiting = pending.waiting_mcp.as_ref()?;
                    (pending.thread == start.thread && waiting.turn == start.turn)
                        .then_some((id, &mut pending.waiting_mcp))
                });
            if let Some((id, details)) = self.translator.bind_started_mcp(&start, waiting) {
                self.turn.describe_permission(id.key(), start.tool, details);
            }
        }
    }
}
