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
            let id = self.next_compaction();
            let mut call = ToolCall::new(id.clone(), "Compact context", ToolKind::Think);
            call.status = ToolStatus::InProgress;
            self.compaction = Some(id);
            out.events.push(ThreadEvent::ToolCall(call));
        }
    }

    pub(super) fn compacted(&mut self, frame: &Value, out: &mut Translation) {
        if let Some(id) = string(frame, "uuid")
            && !self.boundaries.insert(id.to_owned())
        {
            return;
        }
        let metadata = &frame["compact_metadata"];
        let content = match (
            metadata["pre_tokens"].as_u64(),
            metadata["post_tokens"].as_u64(),
        ) {
            (Some(before), Some(after)) => vec![ToolCallContent::Text {
                text: format!("Context reduced from {before} to {after} tokens."),
            }],
            _ => Vec::new(),
        };
        if let Some(id) = self.compaction.take() {
            out.events.push(ThreadEvent::ToolCallUpdate(
                ToolCallUpdate::new(id)
                    .status(ToolStatus::Completed)
                    .content(content),
            ));
        } else {
            let mut call =
                ToolCall::new(self.next_compaction(), "Compact context", ToolKind::Think);
            call.status = ToolStatus::Completed;
            call.content = content;
            out.events.push(ThreadEvent::ToolCall(call));
        }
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
        if let Some(id) = self.compaction.take() {
            out.events.push(ThreadEvent::ToolCallUpdate(
                ToolCallUpdate::new(id)
                    .status(ToolStatus::Failed)
                    .content(vec![ToolCallContent::Text {
                        text: "Claude Code did not report that context compaction completed."
                            .into(),
                    }]),
            ));
        }
    }
}
