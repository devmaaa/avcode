//! Bounded, addressed session compaction rows.

use std::collections::VecDeque;

use avcode_events::{
    ThreadEvent, ToolCall, ToolCallContent, ToolCallId, ToolCallUpdate, ToolKind, ToolStatus,
};
use serde_json::Value;

use super::{Shape, block_text};

const CAPACITY: usize = 16;
const SUMMARY_BYTES: usize = 8 * 1024;
const PREFIX: &str = "avcode:acp-compaction:";

#[derive(Debug, Default)]
pub(super) struct Compactions(VecDeque<(String, Summary)>);

#[derive(Debug, Default)]
struct Summary {
    text: String,
    error: String,
    omitted: bool,
}

impl Compactions {
    pub(super) fn update(&mut self, shape: &mut Shape, value: &Value) -> Option<ThreadEvent> {
        let raw = shape.parsed(
            value["compactionId"]
                .as_str()
                .filter(|id| crate::catalogue::valid_id(id)),
        )?;
        let id = ToolCallId(format!("{PREFIX}{raw}"));
        let (status, chunk) = if value["sessionUpdate"] == "compaction_update" {
            shape.fields(
                value,
                &[
                    "sessionUpdate",
                    "compactionId",
                    "status",
                    "summary",
                    "error",
                ],
            );
            let status = match shape.parsed(value["status"].as_str())? {
                "in_progress" => ToolStatus::InProgress,
                "completed" => ToolStatus::Completed,
                "failed" => ToolStatus::Failed,
                "cancelled" => ToolStatus::Stopped,
                _ => ToolStatus::Unknown,
            };
            (Some(status), None)
        } else {
            shape.fields(value, &["sessionUpdate", "compactionId", "content"]);
            (None, Some(block_text(shape, &value["content"])?))
        };
        let previous = self
            .0
            .iter()
            .position(|(id, _)| id == raw)
            .and_then(|index| self.0.remove(index));
        let is_new = previous.is_none();
        let mut summary = previous.map_or_else(Summary::default, |(_, summary)| summary);
        let changed = summary.patch(shape, value, chunk);
        let content = changed.then(|| summary.content());
        if self.0.len() == CAPACITY {
            self.0.pop_front();
        }
        self.0.push_back((raw.to_owned(), summary));
        if is_new {
            let mut call = ToolCall::new(id, "Context compaction", ToolKind::Other);
            call.status = status.unwrap_or(ToolStatus::InProgress);
            call.content = content.unwrap_or_default();
            Some(ThreadEvent::ToolCall(call))
        } else {
            let mut update = ToolCallUpdate::new(id);
            update.status = status;
            update.content = content;
            Some(ThreadEvent::ToolCallUpdate(update))
        }
    }
}

impl Summary {
    fn patch(&mut self, shape: &mut Shape, value: &Value, chunk: Option<String>) -> bool {
        if let Some(chunk) = chunk {
            self.append(&chunk);
            return true;
        }
        if let Some(summary) = value.get("summary") {
            self.text.clear();
            self.omitted = false;
            if let Some(blocks) = summary.as_array() {
                for block in blocks {
                    if let Some(text) = block_text(shape, block) {
                        self.append(&text);
                    }
                }
            } else if !summary.is_null() {
                shape.drift = true;
            }
        }
        if let Some(error) = value.get("error") {
            let error = shape.optional_text(error).unwrap_or_default();
            self.error = error[..error.floor_char_boundary(SUMMARY_BYTES.min(error.len()))].into();
        }
        value.get("summary").is_some() || value.get("error").is_some()
    }

    fn append(&mut self, text: &str) {
        let limit = SUMMARY_BYTES
            .saturating_sub(self.text.len())
            .min(text.len());
        let end = text.floor_char_boundary(limit);
        self.text.push_str(&text[..end]);
        self.omitted |= end < text.len();
    }

    fn content(&self) -> Vec<ToolCallContent> {
        [
            (!self.text.is_empty()).then(|| self.text.clone()),
            self.omitted.then(|| "Compaction summary shortened.".into()),
            (!self.error.is_empty()).then(|| self.error.clone()),
        ]
        .into_iter()
        .flatten()
        .map(|text| ToolCallContent::Text { text })
        .collect()
    }
}

pub(super) fn tool_id(id: &str) -> ToolCallId {
    if id.starts_with("avcode:acp-") {
        ToolCallId(format!("avcode:acp-tool:{id}"))
    } else {
        ToolCallId(id.to_owned())
    }
}
