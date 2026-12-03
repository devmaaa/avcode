//! Records the outcome of tool calls that a harness left open.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use avcode_events::{
    NativeSubagentItem, StopReason, ThreadEvent, ToolCallContent, ToolCallUpdate,
    ToolOutputRetention, ToolStatus,
};
use avcode_storage::TerminalCheckpoint;

use crate::thread_log::retained_output::tool_update;

#[derive(Clone, Default)]
pub(crate) struct OpenTools(HashMap<(Option<String>, String), OpenTool>, usize);

#[derive(Clone)]
struct OpenTool {
    order: usize,
    terminal: Option<Vec<ToolCallContent>>,
    edit: Option<Arc<ToolCallUpdate>>,
}

impl OpenTools {
    pub(crate) fn observe(&mut self, event: &ThreadEvent) {
        match event {
            ThreadEvent::ToolCall(call) => self.start(None, &call.id.0, call.status),
            ThreadEvent::NativeSubagentEntry {
                id,
                item: NativeSubagentItem::ToolCall(call),
                ..
            } => {
                self.start(Some(id), &call.id.0, call.status);
            }
            _ => {}
        }
        if let Some((native, update)) = tool_update(event) {
            let status = update
                .status
                .or_else(|| update.retention.is_some().then_some(ToolStatus::InProgress));
            self.mark(native, &update.id.0, status);
            let key = (native.map(str::to_owned), update.id.0.clone());
            if let Some(tool) = self.0.get_mut(&key) {
                tool.observe(update);
            }
        }
    }

    fn start(&mut self, native: Option<&str>, id: &str, status: ToolStatus) {
        self.0.remove(&(native.map(str::to_owned), id.to_owned()));
        self.mark(native, id, Some(status));
    }

    fn mark(&mut self, native: Option<&str>, id: &str, status: Option<ToolStatus>) {
        let Some(status) = status else {
            return;
        };
        let key = (native.map(str::to_owned), id.to_owned());
        if status.is_finished() {
            self.0.remove(&key);
        } else {
            self.0.entry(key).or_insert(OpenTool {
                order: self.1,
                terminal: None,
                edit: None,
            });
            self.1 += 1;
        }
    }

    pub(crate) fn mark_projected(&mut self, native: Option<&str>, id: &avcode_events::ToolCallId) {
        self.mark(native, &id.0, Some(ToolStatus::InProgress));
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn native_keys(&self) -> Vec<(String, avcode_events::ToolCallId)> {
        self.0
            .keys()
            .filter_map(|(native, id)| {
                Some((native.clone()?, avcode_events::ToolCallId::new(id.clone())))
            })
            .collect()
    }

    pub(crate) fn restore_native(&mut self, open: Vec<(String, avcode_events::ToolCallId)>) {
        let keys: HashSet<_> = open
            .iter()
            .map(|(scope, tool)| (scope.as_str(), tool.0.as_str()))
            .collect();
        self.0.retain(|(scope, id), _| {
            scope
                .as_ref()
                .is_none_or(|scope| keys.contains(&(scope.as_str(), id.as_str())))
        });
        for (scope, tool) in open {
            self.mark(Some(&scope), &tool.0, Some(ToolStatus::InProgress));
        }
    }

    pub(crate) fn recover(
        &mut self,
        thread: &avcode_events::ThreadId,
        checkpoint: TerminalCheckpoint,
    ) {
        let key = (checkpoint.native, checkpoint.tool.0);
        if let Some(tool) = self.0.get_mut(&key) {
            tool.terminal = Some(checkpoint.content);
        } else {
            let (scope, tool) = &key;
            log::warn!(
                "thread {thread}: skipped terminal checkpoint for tool {tool} in scope {scope:?} because it is not open"
            );
        }
    }

    pub(crate) fn keep_root_open(&mut self, ids: &[avcode_events::ToolCallId]) {
        self.0
            .retain(|(native, id), _| native.is_some() || !ids.iter().any(|tool| &tool.0 == id));
    }

    pub(crate) fn keep_native_open(&mut self, ids: &[String]) {
        self.0
            .retain(|(native, _), _| native.as_ref().is_none_or(|id| !ids.contains(id)));
    }

    pub(crate) fn settle(self, reason: StopReason) -> impl Iterator<Item = ThreadEvent> {
        let mut open: Vec<_> = self.0.into_iter().collect();
        open.sort_unstable_by_key(|(_, tool)| tool.order);
        open.into_iter().map(move |((native, id), tool)| {
            let mut update = tool
                .edit
                .map(Arc::unwrap_or_clone)
                .unwrap_or_else(|| ToolCallUpdate::new(avcode_events::ToolCallId::new(id)))
                .status(status_on_end(reason));
            update.content = update.content.or(tool.terminal);
            match native {
                Some(id) => ThreadEvent::NativeSubagentEntry {
                    id,
                    item: NativeSubagentItem::ToolCallUpdate(update),
                    owning_turn_start: None,
                },
                None => ThreadEvent::ToolCallUpdate(update),
            }
        })
    }
}

impl OpenTool {
    fn observe(&mut self, update: &ToolCallUpdate) {
        match &update.retention {
            Some(ToolOutputRetention::Terminal(content)) => self.terminal = Some(content.clone()),
            Some(ToolOutputRetention::Edit(edit)) => self.edit = Some(edit.clone()),
            None if self.edit.as_ref().is_some_and(|edit| {
                edit.content == update.content
                    && edit.raw_input == update.raw_input
                    && edit.raw_output == update.raw_output
            }) =>
            {
                self.edit = None;
            }
            None => {}
        }
    }
}

pub(crate) fn status_on_end(reason: StopReason) -> ToolStatus {
    if reason == StopReason::Cancelled {
        ToolStatus::Stopped
    } else {
        ToolStatus::Unresolved
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use avcode_events::{ToolCall, ToolCallId, ToolKind};

    #[test]
    fn only_stops_mark_unfinished_tools_stopped() {
        for (reason, status) in [
            (StopReason::Interrupted, ToolStatus::Unresolved),
            (StopReason::Failed, ToolStatus::Unresolved),
            (StopReason::Completed, ToolStatus::Unresolved),
            (StopReason::Cancelled, ToolStatus::Stopped),
        ] {
            let mut open = OpenTools::default();
            for id in ["open", "reported"] {
                open.observe(&ThreadEvent::ToolCall(ToolCall::new(
                    ToolCallId::new(id),
                    "Read",
                    ToolKind::Read,
                )));
            }
            open.observe(&ThreadEvent::ToolCallUpdate(
                ToolCallUpdate::new(ToolCallId::new("reported")).status(ToolStatus::Failed),
            ));
            let events: Vec<_> = open.settle(reason).collect();
            assert!(matches!(&events[..], [ThreadEvent::ToolCallUpdate(update)]
                if update.id.0 == "open" && update.status == Some(status)));
        }
    }
}
