//! Supply the evidence and summary for an explicitly prepared app-only timeline.

use avcode_events::{EngineEvent, PendingPermissionSummary, ThreadActivity, ThreadEvent, ThreadId};
use gpui_kit::{Context, Window};

use super::WorkspaceView;

impl WorkspaceView {
    pub(crate) fn snapshot_apply_permission_timeline(
        &mut self,
        thread: &ThreadId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self.tab_index(thread) else {
            return;
        };
        let Some(mut summary) = self.summary(thread).cloned() else {
            return;
        };
        let tab = &self.tabs[index];
        let entries = tab.history.snapshot_entries();
        let copy = tab.copy.borrow();
        summary.pending_permissions = entries
            .iter()
            .filter_map(|entry| {
                let ThreadEvent::PermissionRequest {
                    id,
                    tool_call,
                    options,
                    subagent,
                    ..
                } = &entry.event
                else {
                    return None;
                };
                copy.pending_permission(id)?;
                Some(PendingPermissionSummary {
                    id: id.clone(),
                    tool_call: tool_call.clone(),
                    seq: entry.seq,
                    options: options.clone(),
                    subagent: subagent.clone(),
                    title: copy
                        .permission_tool(id)
                        .map_or_else(|| "Tool call".to_owned(), |call| call.title.clone()),
                })
            })
            .collect();
        if !summary.pending_permissions.is_empty() {
            summary.activity = ThreadActivity::WaitingForPermission;
        }
        drop(copy);
        let ids: Vec<_> = summary
            .pending_permissions
            .iter()
            .map(|request| request.id.clone())
            .collect();
        self.apply_batch(
            vec![EngineEvent::ThreadSummaryChanged { summary }],
            window,
            cx,
        );
        for id in ids {
            self.tabs[index].snapshot_review(&id, &entries);
        }
    }
}
