//! Reconciles streamed blocks and full assistant messages. Claude can send
//! one assistant envelope per block, including before content_block_stop.

use std::collections::{BTreeMap, HashMap, HashSet};

use avcode_events::{ThreadEvent, ToolCallId};
use serde_json::Value;

use super::result::UsageState;
use super::schema::MESSAGE_FIELDS;
use super::tools::ToolCalls;
use super::{Notice, Translation, inspect_fields, string};

#[derive(Debug, Default)]
pub(super) struct Stream {
    messages: HashMap<String, Message>,
    latest: String,
    active_message: Option<String>,
}

#[derive(Debug, Default)]
struct Message {
    text: BTreeMap<u64, TextBlock>,
    tools: HashMap<u64, ToolBlock>,
    synthetic: bool,
    address: String,
    active: [Option<u64>; 2],
}

#[derive(Debug)]
struct TextBlock {
    kind: TextKind,
    streamed: String,
    full: Option<String>,
    closed: bool,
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
    fn select_message(&mut self, id: &str) -> &mut Message {
        let message = self
            .messages
            .entry(id.to_owned())
            .or_insert_with(|| Message {
                address: format!("{}:{id}", id.len()),
                ..Message::default()
            });
        if self.active_message.as_deref() != Some(id) {
            self.active_message = Some(id.to_owned());
            message.active = [None; 2];
        }
        message
    }

    pub(super) fn retract_answers(&mut self, ids: &[String]) -> Vec<String> {
        ids.iter()
            .filter_map(|id| self.messages.remove(id))
            .flat_map(|message| {
                let address = message.address;
                message.text.into_iter().filter_map(move |(index, block)| {
                    (block.kind == TextKind::Answer).then(|| format!("{address}:{index}"))
                })
            })
            .collect()
    }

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
                .filter(|id| crate::thread_log::bounded_harness_id(id))
                .unwrap_or_default()
                .to_owned();
            let id = self.latest.clone();
            self.select_message(&id).synthetic = super::result::synthetic(&event["message"]);
            return;
        }
        let id = string(frame, "api_message_id")
            .unwrap_or(&self.latest)
            .to_owned();
        if !id.is_empty() && !crate::thread_log::bounded_harness_id(&id) {
            return;
        }
        let message = self.select_message(&id);
        if !message.synthetic {
            message.translate(event, tools, usage, out);
        }
    }

    /// A full envelope preserves the kinds and positions of the streamed blocks.
    pub(super) fn positions_match(&self, message: &Value, blocks: &[Value]) -> bool {
        let id = string(message, "id").unwrap_or(&self.latest);
        blocks.len() > 1
            && self.messages.get(id).is_some_and(|message| {
                message.text.iter().all(|(&position, block)| {
                    blocks.get(position as usize).is_some_and(|candidate| {
                        matches!(
                            (block.kind, string(candidate, "type")),
                            (TextKind::Answer, Some("text"))
                                | (TextKind::Thought, Some("thinking"))
                        )
                    })
                })
            })
    }

    pub(super) fn complete_text(
        &mut self,
        message: &Value,
        (block, position, single, positioned): (&Value, u64, bool, bool),
        matched: &mut HashSet<u64>,
        out: &mut Translation,
    ) {
        inspect_block(block, out);
        let (kind, field) = match string(block, "type") {
            Some("text") => (TextKind::Answer, "text"),
            Some("thinking") => (TextKind::Thought, "thinking"),
            Some("tool_use" | "server_tool_use" | "mcp_tool_use" | "redacted_thinking") => return,
            _ => {
                out.notices
                    .push(Notice::UnknownMessage("assistant content block"));
                return;
            }
        };
        let Some(text) = string(block, field) else {
            return;
        };
        let id = string(message, "id").unwrap_or(&self.latest).to_owned();
        if !id.is_empty() && !crate::thread_log::bounded_harness_id(&id) {
            return;
        }
        self.select_message(&id).complete_text(
            kind,
            text,
            (position, single, positioned),
            matched,
            out,
        );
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
                if let Some(block) = self.text.get_mut(&index) {
                    block.closed = true;
                }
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
        if tools.hosted_result(block, out) {
            return;
        }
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
            Some("tool_use" | "server_tool_use" | "mcp_tool_use") => {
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
            closed: false,
        });
        if block.kind != kind {
            out.notices.push(Notice::DivergingText);
            return;
        }
        block.streamed.push_str(delta);
        if block.full.is_none() {
            self.emit(index, kind, delta, out);
        }
    }

    fn complete_text(
        &mut self,
        kind: TextKind,
        text: &str,
        (position, single, positioned): (u64, bool, bool),
        matched: &mut HashSet<u64>,
        out: &mut Translation,
    ) {
        let index = if positioned {
            position
        } else {
            self.text
                .iter()
                .filter(|(index, block)| block.kind == kind && !matched.contains(index))
                .filter_map(|(index, block)| {
                    block
                        .match_rank(text, *index == position, single)
                        .map(|rank| (rank, *index))
                })
                .min()
                .map(|(_, index)| index)
                .unwrap_or_else(|| self.available_index(position))
        };
        matched.insert(index);
        let block = self.text.entry(index).or_insert_with(|| TextBlock {
            kind,
            streamed: String::new(),
            full: None,
            closed: false,
        });
        let prior = block.full.as_deref().unwrap_or(&block.streamed);
        let suffix = text.strip_prefix(prior).map(str::to_owned);
        if suffix.is_none() {
            let id = format!("{}:{index}", self.address);
            out.events.push(kind.correction(id, text.to_owned()));
        }
        block.full = Some(text.to_owned());
        if let Some(suffix) = suffix {
            self.emit(index, kind, &suffix, out);
        }
    }

    fn available_index(&self, position: u64) -> u64 {
        // An envelope may omit or shift streamed blocks. A new block must
        // never reuse the address of a block of another kind.
        if self.text.contains_key(&position) {
            (0..)
                .find(|index| !self.text.contains_key(index))
                .unwrap_or_default()
        } else {
            position
        }
    }

    fn emit(&mut self, index: u64, kind: TextKind, text: &str, out: &mut Translation) {
        if text.is_empty() {
            return;
        }
        let active = &mut self.active[kind as usize];
        if active.replace(index) != Some(index) {
            let id = format!("{}:{index}", self.address);
            out.events.push(match kind {
                TextKind::Answer => ThreadEvent::MessageItem { id },
                TextKind::Thought => ThreadEvent::ThoughtItem { id },
            });
        }
        let text = text.to_owned();
        out.events.push(match kind {
            TextKind::Answer => ThreadEvent::MessageChunk { text },
            TextKind::Thought => ThreadEvent::ThoughtChunk { text },
        });
    }
}

impl TextBlock {
    fn match_rank(&self, text: &str, at_position: bool, single: bool) -> Option<u8> {
        match self.full.as_deref() {
            Some(full) if full == text => Some(1),
            // Claude also emits blocks with no partial frame. A prior block
            // already confirmed by both streams is not a candidate for a
            // different single-block envelope in that message.
            Some(full) if single && self.closed && full == self.streamed => None,
            None if self.streamed == text && !text.is_empty() => Some(0),
            None if !self.streamed.is_empty()
                && (text.starts_with(&self.streamed) || self.streamed.starts_with(text)) =>
            {
                Some(2)
            }
            _ if at_position => Some(3),
            None if self.streamed.is_empty() => Some(4),
            _ if single => Some(5),
            _ => None,
        }
    }
}

impl TextKind {
    fn correction(self, id: String, text: String) -> ThreadEvent {
        match self {
            Self::Answer => ThreadEvent::MessageCorrected {
                id,
                text,
                continued: false,
            },
            Self::Thought => ThreadEvent::ThoughtCorrected {
                id,
                text,
                continued: false,
            },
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
