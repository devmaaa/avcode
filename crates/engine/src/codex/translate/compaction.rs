//! Reconciles the legacy boundary with the item lifecycle for a turn.

use avcode_events::{
    StopReason, ThreadEvent, ToolCall, ToolCallId, ToolCallUpdate, ToolKind, ToolStatus,
};
use serde_json::Value;

use super::{Translation, field, tool_id};

#[derive(Default)]
pub(super) struct Compaction {
    attempts: Vec<Attempt>,
    marker: Option<usize>,
}

struct Attempt {
    call: ToolCallId,
    item: Option<ToolCallId>,
    status: ToolStatus,
    marked: bool,
}

impl Compaction {
    pub(super) fn marker(&mut self, thread: &str, turn: &str) -> Translation {
        if let Some(attempt) = self.attempts.last_mut() {
            if attempt.marked || matches!(attempt.status, ToolStatus::Failed | ToolStatus::Stopped)
            {
                return Translation::default();
            }
            attempt.marked = true;
            return attempt.set(ToolStatus::Completed);
        }
        let id = tool_id(thread, turn, "compaction:legacy");
        self.marker = Some(self.attempts.len());
        self.add(id, None, ToolStatus::Completed, true)
    }

    pub(super) fn item(&mut self, id: ToolCallId, item: &Value, finished: bool) -> Translation {
        let status = match field(item, "status") {
            "failed" => ToolStatus::Failed,
            "interrupted" => ToolStatus::Stopped,
            _ if finished => ToolStatus::Completed,
            _ => ToolStatus::InProgress,
        };
        if let Some(attempt) = self
            .attempts
            .iter_mut()
            .find(|attempt| attempt.item.as_ref() == Some(&id))
        {
            if attempt.status.is_finished() && !status.is_finished() {
                return Translation::default();
            }
            return attempt.set(status);
        }
        if let Some(index) = self.marker.take()
            && let Some(attempt) = self.attempts.get_mut(index)
        {
            attempt.item = Some(id);
            return if status.is_finished() {
                attempt.set(status)
            } else {
                Translation::default()
            };
        }
        self.add(id.clone(), Some(id), status, false)
    }

    fn add(
        &mut self,
        call: ToolCallId,
        item: Option<ToolCallId>,
        status: ToolStatus,
        marked: bool,
    ) -> Translation {
        let mut event = ToolCall::new(call.clone(), "Compact context", ToolKind::Think);
        event.status = status;
        self.attempts.push(Attempt {
            call,
            item,
            status,
            marked,
        });
        Translation::with(ThreadEvent::ToolCall(event))
    }

    pub(super) fn finish(&mut self, reason: StopReason) -> Translation {
        let status = match reason {
            StopReason::Cancelled => ToolStatus::Stopped,
            StopReason::Failed => ToolStatus::Failed,
            _ => ToolStatus::Unresolved,
        };
        let mut result = Translation::default();
        for attempt in &mut self.attempts {
            if !attempt.status.is_finished() {
                result.append(attempt.set(status));
            }
        }
        result
    }
}

impl Attempt {
    fn set(&mut self, status: ToolStatus) -> Translation {
        if self.status == status {
            return Translation::default();
        }
        self.status = status;
        Translation::with(ThreadEvent::ToolCallUpdate(
            ToolCallUpdate::new(self.call.clone()).status(status),
        ))
    }
}
