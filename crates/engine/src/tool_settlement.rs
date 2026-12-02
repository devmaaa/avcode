//! Records the outcome of tool calls that a harness left open.

use std::collections::HashMap;

use avcode_events::{NativeSubagentItem, StopReason, ThreadEvent, ToolCallUpdate, ToolStatus};

#[derive(Default)]
pub(crate) struct OpenTools(HashMap<(Option<String>, String), usize>, usize);

impl OpenTools {
    pub(crate) fn observe(&mut self, event: &ThreadEvent) {
        match event {
            ThreadEvent::ToolCall(call) => self.mark(None, &call.id.0, Some(call.status)),
            ThreadEvent::ToolCallUpdate(update) => self.mark(None, &update.id.0, update.status),
            ThreadEvent::NativeSubagentEntry { id, item, .. } => match item {
                NativeSubagentItem::ToolCall(call) => {
                    self.mark(Some(id), &call.id.0, Some(call.status));
                }
                NativeSubagentItem::ToolCallUpdate(update) => {
                    self.mark(Some(id), &update.id.0, update.status);
                }
                _ => {}
            },
            _ => {}
        }
    }

    fn mark(&mut self, native: Option<&str>, id: &str, status: Option<ToolStatus>) {
        let Some(status) = status else {
            return;
        };
        let key = (native.map(str::to_owned), id.to_owned());
        if status.is_finished() {
            self.0.remove(&key);
        } else {
            self.0.entry(key).or_insert(self.1);
            self.1 += 1;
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
        open.sort_unstable_by_key(|(_, order)| *order);
        open.into_iter().map(move |((native, id), _)| {
            let update = ToolCallUpdate::new(avcode_events::ToolCallId::new(id))
                .status(status_on_end(reason));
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
