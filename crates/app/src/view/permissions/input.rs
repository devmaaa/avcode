//! Refresh a permission card when its named tool input becomes available or changes.

use avcode_events::{
    NativeSubagentItem, PermissionId, ThreadEvent, ThreadId, ThreadLogEntry, ToolCallId,
    ToolCallUpdate,
};

use crate::thread::Item;
use crate::thread_tab::{PageKind, ThreadTab};

use super::{WorkspaceView, selected};

impl WorkspaceView {
    pub(in crate::view) fn load_decision_history(&mut self, index: usize) {
        if self.visible_thread_index() != Some(index) {
            return;
        }
        let tab = &self.tabs[index];
        if !tab.history.has_older() || tab.history.retry().is_some() {
            return;
        }
        let older_question = self.summary(&tab.info.id).is_some_and(|summary| {
            let copy = tab.copy.borrow();
            summary.pending_questions.iter().any(|question| {
                copy.pending_question(&question.id).is_none()
                    && !copy.question_resolved(&question.id)
            })
        });
        if older_question || selected(tab).is_some_and(|id| needs_history(tab, &id)) {
            self.request_history(index, PageKind::Older);
        }
    }

    pub(in crate::view) fn permission_history_applied(&mut self, thread: &ThreadId) {
        self.permissions.thread.invalidate(thread);
    }

    pub(in crate::view) fn refresh_permission_input(
        &mut self,
        index: usize,
        entries: &[ThreadLogEntry],
    ) -> bool {
        let tab = &self.tabs[index];
        let newest = tab.copy.borrow().last_seq();
        let mut attention_changed = false;
        for (owner, tool_call) in entries
            .iter()
            .filter(|entry| Some(entry.seq) <= newest)
            .filter_map(|entry| revised_tool(&entry.event))
        {
            if selected(tab).is_some_and(|id| names_tool(tab, &id, owner, tool_call)) {
                self.permissions.thread.invalidate(&tab.info.id);
            }
            attention_changed |= self
                .shell
                .attention
                .refresh_tool(&tab.info.id, owner, tool_call);
        }
        if attention_changed {
            self.load_attention_reviews();
        }
        attention_changed && self.shell.page == super::Page::Attention
    }
}

pub(super) fn needs_history(tab: &ThreadTab, id: &PermissionId) -> bool {
    tab.history.has_older() && tab.copy.borrow().permission_input_precedes_history(id)
}

fn names_tool(
    tab: &ThreadTab,
    id: &PermissionId,
    owner: Option<&str>,
    tool_call: &ToolCallId,
) -> bool {
    let copy = tab.copy.borrow();
    let request = copy.pending_permission(id);
    let same_owner =
        matches!(request, Some(Item::Permission { subagent, .. }) if subagent.as_deref() == owner);
    same_owner
        && copy
            .permission_tool(id)
            .is_some_and(|call| &call.id == tool_call)
}

fn revised_tool(event: &ThreadEvent) -> Option<(Option<&str>, &ToolCallId)> {
    match event {
        ThreadEvent::ToolCall(call) => Some((None, &call.id)),
        ThreadEvent::ToolCallUpdate(update) if changes_review(update) => Some((None, &update.id)),
        ThreadEvent::NativeSubagentEntry { id, item, .. } => match item {
            NativeSubagentItem::ToolCall(call) => Some((Some(id), &call.id)),
            NativeSubagentItem::ToolCallUpdate(update) if changes_review(update) => {
                Some((Some(id), &update.id))
            }
            _ => None,
        },
        _ => None,
    }
}

fn changes_review(update: &ToolCallUpdate) -> bool {
    update.kind.is_some()
        || update.raw_input.is_some()
        || update.locations.is_some()
        || update.content.is_some()
}
