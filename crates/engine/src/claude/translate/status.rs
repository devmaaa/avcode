//! Presents Claude's retry and compaction reports in the turn.

use std::collections::HashSet;

use avcode_events::{
    StopReason, ThreadEvent, ToolCall, ToolCallContent, ToolCallId, ToolCallUpdate, ToolKind,
    ToolStatus,
};
use serde_json::Value;

use super::result::ApiRetry;
use super::{Translation, string};

#[derive(Debug, Default)]
pub(super) struct StatusCards {
    prompt_id: String,
    retry: Option<ApiRetry>,
    compaction: Option<ToolCallId>,
    completed_compaction: Option<ToolCallId>,
    compaction_failure: Option<String>,
    cancelling: bool,
    compactions: usize,
    boundaries: HashSet<String>,
}

impl StatusCards {
    pub(super) fn new(prompt_id: &str) -> Self {
        Self {
            prompt_id: prompt_id.to_owned(),
            ..Self::default()
        }
    }

    pub(super) fn retry(&mut self, retry: ApiRetry, out: &mut Translation) {
        if self.retry == Some(retry) {
            return;
        }
        let id = self.retry_id();
        let mut text = format!(
            "Retry {} of {} in {} ms.",
            retry.attempt, retry.total, retry.delay
        );
        if let Some(status) = retry.status {
            text.push_str(&format!(" HTTP status {status}."));
        }
        let content = vec![ToolCallContent::Text { text }];
        if self.retry.replace(retry).is_some() {
            out.events.push(ThreadEvent::ToolCallUpdate(
                ToolCallUpdate::new(id).content(content),
            ));
        } else {
            let mut call = ToolCall::new(id, "Claude Code is retrying", ToolKind::Other);
            call.status = ToolStatus::InProgress;
            call.content = content;
            out.events.push(ThreadEvent::ToolCall(call));
        }
    }

    fn retry_id(&self) -> ToolCallId {
        ToolCallId::new(format!("avcode-{}-retry", self.prompt_id))
    }

    pub(super) fn compacting(&mut self, out: &mut Translation) {
        if self.compaction.is_none() {
            self.completed_compaction = None;
            self.compaction_failure = None;
            let id = self.next_compaction();
            let mut call = ToolCall::new(id.clone(), "Compact context", ToolKind::Think);
            call.status = ToolStatus::InProgress;
            self.compaction = Some(id);
            out.events.push(ThreadEvent::ToolCall(call));
        }
    }

    pub(super) fn cancelling(&mut self) {
        self.cancelling = true;
    }

    pub(super) fn compact_status(&mut self, frame: &Value, out: &mut Translation) {
        match string(frame, "compact_result") {
            Some("success") if self.completed_compaction.is_none() => {
                self.finish_compaction(ToolStatus::Completed, out);
            }
            Some("failed") if self.cancelling => {
                self.finish_compaction(ToolStatus::Stopped, out);
            }
            Some("failed") => {
                if self.compaction_failure.is_some() && self.compaction.is_none() {
                    return;
                }
                let failure = crate::question_form::bounded_text(&frame["compact_error"], 2048)
                    .unwrap_or_else(|| {
                        "Claude Code reported that context compaction failed.".into()
                    });
                self.finish_compaction(ToolStatus::Failed, out);
                self.compaction_failure = Some(failure.clone());
                if let Some(ThreadEvent::ToolCallUpdate(update)) = out.events.last_mut() {
                    update.content = Some(vec![ToolCallContent::Text { text: failure }]);
                }
            }
            None if frame["status"] == "compacting" => self.compacting(out),
            None if frame.get("status").is_some_and(Value::is_null)
                && frame["permissionMode"].is_null()
                && self.compaction.is_some() =>
            {
                self.finish_compaction(ToolStatus::Stopped, out);
            }
            _ => {}
        }
    }

    pub(super) fn compaction_stream(&mut self, frame: &Value, out: &mut Translation) -> bool {
        let event = &frame["event"];
        let block = &event["content_block"];
        let delta = &event["delta"];
        let compacting = match string(event, "type") {
            Some("content_block_start") => block["type"] == "compaction",
            Some("content_block_delta") => delta["type"] == "compaction_delta",
            _ => false,
        };
        if compacting {
            self.compacting(out);
        }
        compacting
    }

    pub(super) fn compacted(&mut self, frame: &Value, out: &mut Translation) {
        if let Some(id) = string(frame, "uuid")
            && !self.boundaries.insert(id.to_owned())
        {
            return;
        }
        if self.completed_compaction.is_none() {
            self.finish_compaction(ToolStatus::Completed, out);
        }
        let metadata = &frame["compact_metadata"];
        let (Some(before), Some(after)) = (
            metadata["pre_tokens"].as_u64(),
            metadata["post_tokens"].as_u64(),
        ) else {
            return;
        };
        if let Some(id) = self.completed_compaction.take() {
            let content = vec![ToolCallContent::Text {
                text: format!("Context reduced from {before} to {after} tokens."),
            }];
            out.events.push(ThreadEvent::ToolCallUpdate(
                ToolCallUpdate::new(id).content(content),
            ));
        }
    }

    fn finish_compaction(&mut self, status: ToolStatus, out: &mut Translation) {
        self.compacting(out);
        if let Some(id) = self.compaction.take() {
            let (title, message) = match status {
                ToolStatus::Completed => ("Context compacted", None),
                ToolStatus::Stopped => ("Context compaction stopped", None),
                _ => (
                    "Context compaction failed",
                    Some("Claude Code did not report that context compaction completed."),
                ),
            };
            let mut update = ToolCallUpdate::new(id.clone()).status(status);
            update.title = Some(title.into());
            update.content = message.map(|text| vec![ToolCallContent::Text { text: text.into() }]);
            out.events.push(ThreadEvent::ToolCallUpdate(update));
            if status == ToolStatus::Completed {
                self.completed_compaction = Some(id);
            }
        }
    }

    pub(super) fn failed_command(&self, frame: &Value) -> Option<crate::driver::DriverError> {
        if frame["local_command"] != "compact" {
            return None;
        }
        self.compaction_failure
            .as_ref()
            .map(crate::driver::DriverError::new)
    }

    fn next_compaction(&mut self) -> ToolCallId {
        self.compactions += 1;
        ToolCallId::new(format!(
            "avcode-{}-compaction-{}",
            self.prompt_id, self.compactions
        ))
    }

    pub(super) fn settle(&mut self, reason: StopReason, out: &mut Translation) {
        if self.retry.take().is_some() {
            let failed = matches!(
                reason,
                StopReason::Failed | StopReason::Cancelled | StopReason::Interrupted
            );
            let (title, status) = if failed {
                ("Claude Code stopped retrying", ToolStatus::Failed)
            } else {
                ("Claude Code retried the request", ToolStatus::Completed)
            };
            let mut update = ToolCallUpdate::new(self.retry_id()).status(status);
            update.title = Some(title.into());
            out.events.push(ThreadEvent::ToolCallUpdate(update));
        }
        if self.compaction.is_some() {
            let status = if matches!(reason, StopReason::Cancelled | StopReason::Interrupted) {
                ToolStatus::Stopped
            } else {
                ToolStatus::Failed
            };
            self.finish_compaction(status, out);
        }
    }
}
