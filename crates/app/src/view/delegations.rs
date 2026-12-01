//! Thread navigation and command routing for delegations.

use crate::thread::questions::DecisionId;
use avcode_events::{
    EngineEvent, RejectionKind, RequestId, ThreadActivity, ThreadId, ThreadSummary,
};
use gpui_kit::*;

use crate::conversation::delegation::command::Operation;
use crate::thread_tab::Replay;

use super::WorkspaceView;

mod confirm_cancel;
mod header;
pub(super) use confirm_cancel::Confirmation;

pub(crate) struct Control {
    pub(crate) pending: bool,
    pub(crate) unavailable: bool,
}

impl WorkspaceView {
    #[cfg(feature = "snapshots")]
    pub(crate) fn snapshot_delegation_mode(
        &mut self,
        mode: avcode_events::PermissionMode,
        cx: &mut Context<Self>,
    ) {
        if let Some(index) = self.active_index() {
            self.send_command(avcode_events::Command::SetPermissionMode {
                thread: self.tabs[index].info.id.clone(),
                mode,
                request: None,
            });
            cx.notify();
        }
    }

    pub(crate) fn toggle_delegation_preview(
        &mut self,
        thread: &ThreadId,
        item: usize,
        cx: &mut Context<Self>,
    ) {
        if let Some(index) = self.tab_index(thread) {
            let preview = &mut self.tabs[index].conversation.delegation_preview;
            *preview = (*preview != Some(item)).then_some(item);
            cx.notify();
        }
    }

    pub(crate) fn delegation_summary(&self, id: &ThreadId) -> Option<&ThreadSummary> {
        self.summary(id)
    }

    pub(crate) fn delegation_control(&self, thread: &ThreadId, operation: &Operation) -> Control {
        let pending = self.tab_index(thread).is_some_and(|index| {
            self.tabs[index]
                .conversation
                .delegation_commands
                .pending(operation)
        });
        let unavailable = self.conversation.disconnected
            || self
                .summary(thread)
                .is_some_and(|thread| thread.archived || !self.can_use(&thread.info.driver));
        Control {
            pending,
            unavailable,
        }
    }

    pub(crate) fn send_delegation_command(
        &mut self,
        thread: &ThreadId,
        operation: Operation,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self.tab_index(thread) else {
            return;
        };
        let control = self.delegation_control(thread, &operation);
        if control.pending || control.unavailable {
            return;
        }
        let request = self.request_id();
        let command = operation.command(thread.clone(), request);
        self.tabs[index]
            .conversation
            .delegation_commands
            .start(operation, request);
        self.send_command(command);
        cx.notify();
    }

    pub(super) fn acknowledge_delegation(&mut self, event: &EngineEvent) -> bool {
        match event {
            EngineEvent::SubtreeStopAccepted {
                root: parent,
                request: Some(request),
                ..
            }
            | EngineEvent::DelegationCancelled {
                parent,
                request: Some(request),
                ..
            }
            | EngineEvent::DelegationResultsDeliveryAccepted {
                parent,
                request: Some(request),
                ..
            } => self.finish_delegation_command(Some(parent), *request, None),
            _ => false,
        }
    }

    pub(super) fn finish_delegation_command(
        &mut self,
        thread: Option<&ThreadId>,
        request: RequestId,
        rejection: Option<RejectionKind>,
    ) -> bool {
        if let Some(index) = thread.and_then(|id| self.tab_index(id)) {
            return self.tabs[index]
                .conversation
                .delegation_commands
                .finish(request, rejection);
        }
        self.tabs.iter_mut().any(|tab| {
            tab.conversation
                .delegation_commands
                .finish(request, rejection)
        })
    }

    pub(crate) fn open_delegated_thread(
        &mut self,
        child: &ThreadId,
        decision: Option<DecisionId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(active) = self.active_index() {
            // Keep the parent's reading anchor even if a wake arrives while
            // the child is selected.
            self.tabs[active].list.pause_following_tail();
        }
        self.select_thread(child, window, cx);
        if let Some(index) = self.active_index()
            && self.tabs[index].info.id == *child
            && let Some(decision) = decision
        {
            self.tabs[index].conversation.decision_jump = Some(decision);
            self.focus_delegated_permission(child, window, cx);
        }
    }

    pub(super) fn focus_delegated_permission(
        &mut self,
        child: &ThreadId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self.active_index().filter(|&index| {
            self.tabs[index].info.id == *child && self.tabs[index].replay == Replay::Ready
        }) else {
            return;
        };
        let Some(decision) = self.tabs[index].conversation.decision_jump.clone() else {
            return;
        };
        let tab = &self.tabs[index];
        let copy = tab.copy.borrow();
        let (pending, item) = match &decision {
            DecisionId::Permission(id) => (
                copy.pending_permission(id).is_some(),
                copy.permission_position(id).map(|(item, _)| item),
            ),
            DecisionId::Question(id) => (copy.pending_question(id).is_some(), None),
        };
        drop(copy);
        if !pending {
            let waiting = self.summary(child).is_some_and(|summary| match &decision {
                DecisionId::Permission(id) => summary
                    .pending_permissions
                    .iter()
                    .any(|pending| &pending.id == id),
                DecisionId::Question(id) => summary
                    .pending_questions
                    .iter()
                    .any(|pending| &pending.id == id),
            });
            if waiting && tab.history.has_older() && tab.history.retry().is_none() {
                self.request_history(index, crate::thread_tab::PageKind::Older);
            } else if !waiting {
                self.tabs[index].conversation.decision_jump = None;
            }
            return;
        }
        let tab = &mut self.tabs[index];
        tab.conversation.decision_jump = None;
        tab.conversation.decision_shown = Some(decision);
        tab.sync_list();
        if let Some(item) = item {
            self.reveal_conversation_item(child, item, false, cx);
        }
        self.focus_permission(window, cx);
    }

    pub(super) fn delegation_summary_changed(&self, summary: &ThreadSummary) {
        let changed = self.summary(&summary.info.id).is_none_or(|previous| {
            previous.activity != summary.activity
                || previous.pending_permissions != summary.pending_permissions
                || previous.pending_questions != summary.pending_questions
                || previous.active_step != summary.active_step
        });
        if !changed {
            return;
        }
        let Some(parent) = summary
            .info
            .parent
            .as_ref()
            .and_then(|id| self.tab_index(id))
        else {
            return;
        };
        let tab = &self.tabs[parent];
        let copy = tab.copy.borrow();
        let row = copy
            .delegations
            .for_child(&summary.info.id)
            .and_then(|card| card.item)
            .and_then(|item| copy.timeline.row(item));
        if let Some(row) = row.filter(|&row| row < tab.list.item_count()) {
            tab.list.remeasure_items(row..row + 1);
        }
    }

    pub(crate) fn delegated_active_step(&self, thread: &ThreadId) -> Option<String> {
        self.summary(thread)?
            .active_step
            .as_deref()
            .map(|step| crate::permission::visible_controls(step).into_owned())
    }

    pub(crate) fn delegated_stop_from_parent(&self, child: &ThreadId, parent: &ThreadId) -> bool {
        self.tab_index(parent).is_some_and(|index| {
            self.tabs[index]
                .copy
                .borrow()
                .delegations
                .for_child(child)
                .is_some_and(|card| card.stopped_by_parent && card.settled())
        })
    }

    pub(super) fn waiting_on_delegations(&self, index: usize) -> bool {
        self.summary(&self.tabs[index].info.id)
            .and_then(|summary| summary.delegations)
            .is_some_and(|overview| overview.unfinished > 0)
    }

    pub(crate) fn delegated_stop_count(&self, parent: &ThreadId) -> usize {
        self.shell
            .summaries
            .values()
            .filter(|thread| {
                let working = matches!(
                    thread.activity,
                    ThreadActivity::Running
                        | ThreadActivity::WaitingForPermission
                        | ThreadActivity::WaitingForQuestion
                );
                working && belongs_to(thread, parent, |id| self.summary(id))
            })
            .count()
    }
}

fn belongs_to<'a>(
    thread: &ThreadSummary,
    root: &ThreadId,
    lookup: impl Fn(&ThreadId) -> Option<&'a ThreadSummary>,
) -> bool {
    if &thread.info.id == root {
        return true;
    }
    let mut ancestors = std::collections::HashSet::new();
    let mut current = thread.info.parent.as_ref();
    while let Some(parent) = current {
        if parent == root {
            return true;
        }
        if !ancestors.insert(parent.clone()) {
            break;
        }
        current = lookup(parent).and_then(|row| row.info.parent.as_ref());
    }
    false
}
