//! Routes activity carrying the identity of a settled Codex turn.

use avcode_events::{NativeTimelineGapReason, SubagentStatus, ThreadEvent};
use serde_json::Value;

use super::{Translation, Translator, child_method, identity, thread_parent};

impl Translator {
    pub(in crate::codex) fn finish_disconnected(
        &mut self,
        reason: avcode_events::StopReason,
    ) -> Vec<ThreadEvent> {
        let status = crate::tool_settlement::status_on_end(reason);
        let mut out = self.root.tools.finish_output(status, &[]);
        for (id, child) in &mut self.native.children {
            for turn in child.turns.values_mut() {
                let mut settled = turn.activity.tools.finish_output(status, &[]);
                settled.tag(id);
                out.append(settled);
            }
        }
        out.events
    }

    pub(in crate::codex) fn late_notification(
        &mut self,
        method: &str,
        params: &Value,
    ) -> Option<Vec<ThreadEvent>> {
        if self.root.owns(params) {
            if let Some(out) = self.root.late_command(method, params) {
                return Some(out.events);
            }
            if method == "hook/completed" {
                return Some(self.root.hook_completed(params).events);
            }
            let mut out = Translation::default();
            self.collaboration(
                &self.root.thread.clone(),
                &self.root.turn.clone(),
                method,
                params,
                &mut out,
            );
            return (!out.events.is_empty()).then_some(out.events);
        }
        let owns_child =
            identity(params, "threadId").is_some_and(|id| self.native.children.contains_key(id));
        let owns_spawn = method == "thread/started"
            && thread_parent(&params["thread"])
                .ok()
                .flatten()
                .is_some_and(|id| self.native.children.contains_key(id));
        if (owns_child && child_method(method)) || owns_spawn {
            return Some(self.route(method, params).events);
        }
        None
    }

    pub(in crate::codex) fn native_gaps(
        &self,
        reason: NativeTimelineGapReason,
    ) -> Vec<ThreadEvent> {
        self.native
            .children
            .iter()
            .filter(|(_, child)| {
                matches!(
                    child.status,
                    SubagentStatus::Started
                        | SubagentStatus::Running
                        | SubagentStatus::RequiresAction
                )
            })
            .map(|(id, _)| ThreadEvent::NativeTimelineGap {
                id: id.clone(),
                reason,
            })
            .collect()
    }
}
