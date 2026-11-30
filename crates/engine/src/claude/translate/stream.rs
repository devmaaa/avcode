//! Reconciles streamed blocks and full assistant messages. Claude can send
//! one assistant envelope per block, including before content_block_stop.

use std::collections::{BTreeMap, HashMap, HashSet};

use avcode_events::{ThreadEvent, ToolCallId};
use serde_json::Value;

use super::result::UsageState;
use super::tools::ToolCalls;
use super::{MESSAGE_FIELDS, Notice, Translation, inspect_fields, string};

#[derive(Debug, Default)]
pub(super) struct Stream {
    messages: HashMap<String, Message>,
    latest: String,
}

#[derive(Debug, Default)]
struct Message {
    text: BTreeMap<u64, TextBlock>,
    tools: HashMap<u64, ToolBlock>,
    synthetic: bool,
}

#[derive(Debug)]
struct TextBlock {
    kind: TextKind,
    streamed: String,
    full: Option<String>,
}

#[derive(Debug)]
struct ToolBlock {
    id: ToolCallId,
    input: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TextKind {
    Answer,
    Thought,
}

impl Stream {
    pub(super) fn translate(
        &mut self,
        frame: &Value,
        tools: &mut ToolCalls,
        usage: &mut UsageState,
        out: &mut Translation,
    ) {
        let event = &frame["event"];
        inspect_fields(
            event,
            "stream event",
            &[
                "type",
                "message",
                "index",
                "content_block",
                "delta",
                "usage",
                "context_management",
            ],
            out,
        );
        if string(event, "type") == Some("message_start") {
            inspect_fields(&event["message"], "stream message", MESSAGE_FIELDS, out);
            self.latest = string(&event["message"], "id")
                .or_else(|| string(frame, "api_message_id"))
                .unwrap_or_default()
                .to_owned();
            self.messages
                .entry(self.latest.clone())
                .or_default()
                .synthetic = super::result::synthetic(&event["message"]);
            return;
        }
        let id = string(frame, "api_message_id").unwrap_or(&self.latest);
        let message = self.messages.entry(id.to_owned()).or_default();
        if !message.synthetic {
            message.translate(event, tools, usage, out);
        }
    }

    pub(super) fn complete_text(
        &mut self,
        message: &Value,
        block: &Value,
        matched: &mut HashSet<u64>,
        single: bool,
        out: &mut Translation,
    ) {
        inspect_block(block, out);
        let (kind, field) = match string(block, "type") {
            Some("text") => (TextKind::Answer, "text"),
            Some("thinking") => (TextKind::Thought, "thinking"),
            Some("tool_use" | "server_tool_use" | "redacted_thinking") => return,
            _ => {
                out.notices
                    .push(Notice::UnknownMessage("assistant content block"));
                return;
            }
        };
        let Some(text) = string(block, field).filter(|text| !text.is_empty()) else {
            return;
        };
        let id = string(message, "id").unwrap_or(&self.latest);
        let message = self.messages.entry(id.to_owned()).or_default();
        message.complete_text(kind, text, matched, single, out);
    }
}

impl Message {
    fn translate(
        &mut self,
        event: &Value,
        tools: &mut ToolCalls,
        usage: &mut UsageState,
        out: &mut Translation,
    ) {
        let index = event["index"].as_u64().unwrap_or_default();
        match string(event, "type") {
            Some("content_block_start") => self.start(index, &event["content_block"], tools, out),
            Some("content_block_delta") => self.delta(index, &event["delta"], out),
            Some("content_block_stop") => {
                if let Some(block) = self.tools.remove(&index)
                    && !block.input.is_empty()
                    && tools.needs_input(&block.id)
                {
                    match serde_json::from_str::<Value>(&block.input) {
                        Ok(input) if input.is_object() => tools.set_input(&block.id, &input, out),
                        _ => out.notices.push(Notice::MissingData("complete tool input")),
                    }
                }
            }
            Some("message_delta") => {
                inspect_fields(
                    &event["delta"],
                    "message delta",
                    &["stop_reason", "stop_sequence", "stop_details", "container"],
                    out,
                );
                usage.observe_delta(&event["usage"], out);
            }
            Some("message_stop" | "ping") => {}
            _ => out
                .notices
                .push(Notice::UnknownMessage("stream event type")),
        }
    }

    fn start(&mut self, index: u64, block: &Value, tools: &mut ToolCalls, out: &mut Translation) {
        inspect_block(block, out);
        match string(block, "type") {
            Some("text") => self.text_delta(
                index,
                TextKind::Answer,
                string(block, "text").unwrap_or_default(),
                out,
            ),
            Some("thinking") => self.text_delta(
                index,
                TextKind::Thought,
                string(block, "thinking").unwrap_or_default(),
                out,
            ),
            Some("tool_use" | "server_tool_use") => {
                if let Some(id) = tools.start(block, out) {
                    self.tools.insert(
                        index,
                        ToolBlock {
                            id,
                            input: String::new(),
                        },
                    );
                }
            }
            Some("web_search_tool_result") => {
                tools.hosted_result(block, out);
            }
            Some("redacted_thinking") => {}
            _ => out
                .notices
                .push(Notice::UnknownMessage("stream content block")),
        }
    }

    fn delta(&mut self, index: u64, delta: &Value, out: &mut Translation) {
        inspect_fields(
            delta,
            "content delta",
            &["type", "text", "thinking", "partial_json", "signature"],
            out,
        );
        match string(delta, "type") {
            Some("text_delta" | "thinking_delta") => {
                let (kind, field) = if delta["type"] == "text_delta" {
                    (TextKind::Answer, "text")
                } else {
                    (TextKind::Thought, "thinking")
                };
                if let Some(text) = string(delta, field) {
                    self.text_delta(index, kind, text, out);
                } else {
                    out.notices.push(Notice::MissingData("streamed text delta"));
                }
            }
            Some("input_json_delta") => {
                if let Some(block) = self.tools.get_mut(&index)
                    && let Some(partial) = string(delta, "partial_json")
                {
                    block.input.push_str(partial);
                }
            }
            Some("signature_delta") => {}
            _ => out
                .notices
                .push(Notice::UnknownMessage("content delta type")),
        }
    }

    fn text_delta(&mut self, index: u64, kind: TextKind, delta: &str, out: &mut Translation) {
        let block = self.text.entry(index).or_insert_with(|| TextBlock {
            kind,
            streamed: String::new(),
            full: None,
        });
        if block.kind != kind {
            out.notices.push(Notice::DivergingText);
            return;
        }
        let previous_len = block.streamed.len();
        block.streamed.push_str(delta);
        match block.full.as_deref() {
            None => kind.emit(delta, out),
            Some(full) if full.starts_with(&block.streamed) => {}
            Some(full) if block.streamed.starts_with(full) => {
                let emitted = previous_len.max(full.len());
                if let Some(suffix) = block.streamed.get(emitted..) {
                    kind.emit(suffix, out);
                }
            }
            Some(_) => out.notices.push(Notice::DivergingText),
        }
    }

    fn complete_text(
        &mut self,
        kind: TextKind,
        text: &str,
        matched: &mut HashSet<u64>,
        single: bool,
        out: &mut Translation,
    ) {
        let blocks = || {
            self.text
                .iter()
                .filter(|(index, block)| block.kind == kind && !matched.contains(index))
        };
        // An envelope may omit blocks. Prefer the content of an unused
        // stream block over its array position, consuming a match only once.
        let index = blocks()
            .filter_map(|(index, block)| block.match_rank(text, single).map(|rank| (rank, *index)))
            .min()
            .map(|(_, index)| index);
        match index.and_then(|index| self.text.get_mut(&index).map(|block| (index, block))) {
            Some((index, block)) => {
                matched.insert(index);
                block.complete(text, out);
            }
            None => kind.emit(text, out),
        }
    }
}

impl TextBlock {
    fn match_rank(&self, text: &str, single: bool) -> Option<u8> {
        match self.full.as_deref() {
            Some(full) if full == text => Some(2),
            Some(_) => None,
            None if self.streamed == text => Some(0),
            None if !self.streamed.is_empty()
                && (text.starts_with(&self.streamed) || self.streamed.starts_with(text)) =>
            {
                Some(1)
            }
            None if self.streamed.is_empty() => Some(3),
            None if single => Some(4),
            None => None,
        }
    }

    fn complete(&mut self, text: &str, out: &mut Translation) {
        let emitted = self
            .full
            .as_deref()
            .filter(|full| !self.streamed.starts_with(full))
            .unwrap_or(&self.streamed);
        if let Some(suffix) = text.strip_prefix(emitted) {
            self.kind.emit(suffix, out);
            self.full = Some(text.to_owned());
        } else if !emitted.starts_with(text) {
            // A divergent snapshot cannot retract chunks already published.
            out.notices.push(Notice::DivergingText);
            self.full = Some(emitted.to_owned());
        } else if self.full.is_none() {
            self.full = Some(emitted.to_owned());
        }
    }
}

impl TextKind {
    fn emit(self, text: &str, out: &mut Translation) {
        if !text.is_empty() {
            let text = text.to_owned();
            out.events.push(match self {
                Self::Answer => ThreadEvent::MessageChunk { text },
                Self::Thought => ThreadEvent::ThoughtChunk { text },
            });
        }
    }
}

fn inspect_block(block: &Value, out: &mut Translation) {
    inspect_fields(
        block,
        "assistant content block",
        &[
            "type",
            "text",
            "thinking",
            "signature",
            "data",
            "id",
            "name",
            "input",
            "caller",
            "citations",
        ],
        out,
    );
}
