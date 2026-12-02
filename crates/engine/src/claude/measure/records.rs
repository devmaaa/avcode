//! Adapt saved records to the driver's wire translator and frame inferred turns.

use std::collections::{BTreeMap, HashMap};
use std::mem;

use avcode_events::{StopReason, ThreadEvent};
use serde::Serialize;
use serde_json::{Value, json};

use super::super::translate::{Action, Notice, Translator};
use crate::tool_settlement::OpenTools;

#[derive(Debug, Default, Serialize, serde::Deserialize)]
pub struct Records {
    pub kinds: BTreeMap<String, u64>,
    pub notices: BTreeMap<String, u64>,
    pub omitted_fields: BTreeMap<String, u64>,
    pub prompts: u64,
    pub inferred_ends: u64,
    pub unknown_ends: u64,
    pub compactions: Vec<Compaction>,
}

#[derive(Debug, Serialize, serde::Deserialize)]
pub struct Compaction {
    pub shown: bool,
    pub before: Option<u64>,
    pub after: Option<u64>,
}

#[derive(Default)]
pub(super) struct Converter {
    translator: Translator,
    tools: OpenTools,
    pub(super) records: Records,
    open: bool,
    last_stop: Option<StopReason>,
    block_indices: HashMap<(String, &'static str), u64>,
}

pub(super) enum Event {
    Open(String),
    Thread(Box<ThreadEvent>),
}

impl Event {
    fn thread(event: ThreadEvent) -> Self {
        Self::Thread(Box::new(event))
    }
}

impl Converter {
    pub(super) fn record(&mut self, mut row: Value) -> (&'static str, Vec<Event>) {
        let kind = kind(&row);
        count(&mut self.records.kinds, kind);
        let mut events = Vec::new();
        if !matches!(
            kind,
            "user"
                | "assistant"
                | "system"
                | "result"
                | "stream_event"
                | "tool_progress"
                | "rate_limit_event"
                | "keep_alive"
        ) {
            return (kind, events);
        }
        if row["isSidechain"] == true && row["parent_tool_use_id"].is_null() {
            count(
                &mut self.records.notices,
                "sidechain without a parent tool call",
            );
            return (kind, events);
        }
        if kind == "user"
            && row["parent_tool_use_id"].is_null()
            && let Some(prompt) = prompt(&row)
        {
            self.finish_into(&mut events);
            self.records.prompts += 1;
            let key = format!("saved-{}", self.records.prompts);
            let prior = mem::take(&mut self.translator).into_history();
            self.translator = Translator::with_history(prior, &key);
            self.open = true;
            events.push(Event::Open(prompt));
        }
        if kind == "assistant" {
            self.inspect_saved_blocks(&row);
        }
        let Some(object) = row.as_object_mut() else {
            return (kind, events);
        };
        let fields = object.len();
        object.retain(|key, _| WIRE_FIELDS.contains(&key.as_str()));
        *self.records.omitted_fields.entry(kind.into()).or_default() +=
            (fields - object.len()) as u64;
        self.translate(kind, &mut row, &mut events);
        (kind, events)
    }

    pub(super) fn finish(&mut self) -> Vec<Event> {
        let mut events = Vec::new();
        self.finish_into(&mut events);
        events
    }

    fn inspect_saved_blocks(&mut self, row: &Value) {
        let (Some(id), Some(index)) =
            (row["message"]["id"].as_str(), row["apiBlockIndex"].as_u64())
        else {
            return;
        };
        let Some(block) = row["message"]["content"].as_array().and_then(|blocks| {
            let [block] = blocks.as_slice() else {
                return None;
            };
            Some(block)
        }) else {
            return;
        };
        let label = match block["type"].as_str() {
            Some("text") => "answer",
            Some("thinking") => "thought",
            _ => return,
        };
        if self
            .block_indices
            .insert((id.to_owned(), label), index)
            .is_some_and(|before| before != index)
        {
            count(
                &mut self.records.notices,
                &format!("assistant: distinct {label} blocks share a message"),
            );
        }
    }

    fn translate(&mut self, kind: &str, row: &mut Value, events: &mut Vec<Event>) {
        let is_boundary = kind == "system" && row["subtype"] == "compact_boundary";
        let compact = is_boundary.then(|| compact_metadata(row));
        if kind == "assistant" && row["parent_tool_use_id"].is_null() {
            self.last_stop = stop_reason(row);
        }
        let translated = self.translator.translate(row);
        if let Some((before, after)) = compact {
            self.records.compactions.push(Compaction {
                shown: !translated.events.is_empty(),
                before,
                after,
            });
        }
        for notice in translated.notices {
            count(
                &mut self.records.notices,
                &format!("{kind}: {}", notice_label(&notice)),
            );
        }
        for event in translated.events {
            match event {
                ThreadEvent::MessageCorrected { .. } => {
                    count(&mut self.records.notices, "assistant: answer corrections");
                }
                ThreadEvent::ThoughtCorrected { .. } => {
                    count(&mut self.records.notices, "assistant: thought corrections");
                }
                _ => {}
            }
            self.tools.observe(&event);
            events.push(Event::thread(event));
        }
        if let Some(Action::End { reason, .. }) = translated.action {
            self.end(reason, events);
        }
    }

    fn finish_into(&mut self, events: &mut Vec<Event>) {
        if self.open {
            let reason = self.last_stop.take().unwrap_or(StopReason::Unknown);
            self.records.inferred_ends += 1;
            self.records.unknown_ends += u64::from(reason == StopReason::Unknown);
            self.end(reason, events);
        }
    }

    fn end(&mut self, reason: StopReason, events: &mut Vec<Event>) {
        for event in self.translator.finish(reason) {
            self.tools.observe(&event);
            events.push(Event::thread(event));
        }
        let mut tools = mem::take(&mut self.tools);
        if reason == StopReason::Completed {
            tools.keep_native_open(&self.translator.unfinished_background());
        }
        events.extend(tools.settle(reason).map(Event::thread));
        if self.open {
            events.push(Event::thread(ThreadEvent::TurnEnd {
                reason,
                failure: None,
                detail: None,
                stop_origin: None,
            }));
        }
        self.open = false;
        self.last_stop = None;
        self.block_indices.clear();
    }
}

fn prompt(row: &Value) -> Option<String> {
    if row["isMeta"] == true
        || row["isCompactSummary"] == true
        || row["isVisibleInTranscriptOnly"] == true
        || row["isReplay"] == true
    {
        return None;
    }
    let content = &row["message"]["content"];
    if let Some(text) = content.as_str() {
        return (!text.is_empty()).then(|| text.to_owned());
    }
    let blocks = content.as_array()?;
    if blocks.iter().any(|block| block["type"] == "tool_result") {
        return None;
    }
    let text = blocks
        .iter()
        .filter_map(|block| {
            (block["type"] == "text")
                .then(|| block["text"].as_str())
                .flatten()
        })
        .collect::<Vec<_>>()
        .join("\n");
    (!text.is_empty()).then_some(text)
}

fn compact_metadata(row: &mut Value) -> (Option<u64>, Option<u64>) {
    let before = row["compact_metadata"]["pre_tokens"]
        .as_u64()
        .or_else(|| row["compactMetadata"]["preTokens"].as_u64());
    let after = row["compact_metadata"]["post_tokens"]
        .as_u64()
        .or_else(|| row["compactMetadata"]["postTokens"].as_u64());
    if let Some(object) = row.as_object_mut() {
        object.remove("compactMetadata");
        object.insert(
            "compact_metadata".into(),
            json!({"pre_tokens": before, "post_tokens": after}),
        );
    }
    (before, after)
}

fn stop_reason(row: &Value) -> Option<StopReason> {
    match row["message"]["stop_reason"].as_str()? {
        "end_turn" | "stop_sequence" if row["error"].is_null() => Some(StopReason::Completed),
        "max_tokens" => Some(StopReason::MaxTokens),
        "refusal" => Some(StopReason::Refusal),
        "model_context_window_exceeded" => Some(StopReason::ContextWindowExceeded),
        _ => None,
    }
}

fn notice_label(notice: &Notice) -> String {
    match notice {
        Notice::ApiRetry(_) => "API retry".into(),
        _ => notice.to_string(),
    }
}

fn count(counts: &mut BTreeMap<String, u64>, label: &str) {
    *counts.entry(label.into()).or_default() += 1;
}

pub(super) fn kind(row: &Value) -> &'static str {
    let Some(name) = row["type"].as_str() else {
        return "missing kind";
    };
    // Only known protocol labels can enter the stats.
    KINDS
        .iter()
        .copied()
        .find(|kind| *kind == name)
        .unwrap_or("unknown kind")
}

const KINDS: &[&str] = &[
    "assistant",
    "user",
    "system",
    "result",
    "stream_event",
    "tool_progress",
    "keep_alive",
    "rate_limit_event",
    "attachment",
    "data-flow-records",
    "api-request",
    "api-request-blob",
    "last-prompt",
    "custom-title",
    "session-owner",
    "atis-latch",
    "queue-operation",
    "agent-name",
    "mode",
    "tools-used",
    "cost-state",
    "derived-from",
    "api-request-shape",
    "file-history-snapshot",
    "progress",
    "summary",
];

const WIRE_FIELDS: &[&str] = &[
    "type",
    "subtype",
    "uuid",
    "message",
    "error",
    "session_id",
    "parent_tool_use_id",
    "event",
    "tool_use_result",
    "toolUseResult",
    "status",
    "compactMetadata",
    "compact_metadata",
    "retracted_message_uuids",
    "task_id",
    "tool_use_id",
    "tool_name",
    "elapsed_time_seconds",
    "rate_limit_info",
    "usage",
    "modelUsage",
    "is_error",
    "stop_reason",
    "terminal_reason",
    "duration_ms",
    "errors",
    "result",
];

#[cfg(test)]
mod tests;
