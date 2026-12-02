//! Translates the root or one native subagent's message and tool stream.

use std::collections::HashSet;

use avcode_events::{ThreadEvent, ToolStatus};
use serde_json::Value;
use sha2::{Digest as _, Sha256};

use super::background::ShellTasks;
use super::result::{self, UsageState};
use super::schema::MESSAGE_FIELDS;
use super::stream::Stream;
use super::tools::{self, ToolCalls};
use super::{Notice, Subagents, Translation, blocks, inspect_fields, retracted, string};

#[derive(Debug, Default)]
pub(super) struct Conversation {
    stream: Stream,
    pub(super) tools: ToolCalls,
    pub(super) usage: UsageState,
    assistant_frames: HashSet<AssistantFrame>,
    pub(super) assistant_error: Option<result::ApiFailure>,
    messages: retracted::Messages,
}

#[derive(Debug, PartialEq, Eq, Hash)]
struct AssistantFrame {
    envelope_id: String,
    blocks: [u8; 32],
}

impl AssistantFrame {
    fn identity(frame: &Value, message: &Value) -> Option<Self> {
        let id = string(frame, "uuid").or_else(|| string(message, "id"))?;
        if !crate::thread_log::bounded_harness_id(id) {
            return None;
        }
        let blocks = Sha256::digest(message.get("content")?.to_string()).into();
        Some(Self {
            envelope_id: id.to_owned(),
            blocks,
        })
    }
}

impl Conversation {
    pub(super) fn translate(
        &mut self,
        frame: &Value,
        parent: Option<&str>,
        subagents: &mut Subagents,
        shells: Option<&mut ShellTasks>,
        out: &mut Translation,
    ) {
        match string(frame, "type") {
            Some("stream_event") => {
                if frame["event"]["type"] == "message_start" {
                    self.observe_model(&frame["event"]["message"], parent, out);
                }
                self.stream
                    .translate(frame, &mut self.tools, &mut self.usage, out);
                let event = &frame["event"];
                let block = &event["content_block"];
                if event["type"] == "content_block_start"
                    && block["type"] == "tool_use"
                    && string(block, "name").is_some_and(tools::is_subagent)
                    && let Some(id) = string(block, "id").filter(|id| !id.is_empty())
                {
                    subagents.announce(id, parent, &block["input"], out);
                }
            }
            Some("assistant") => self.assistant(frame, parent, subagents, out),
            Some("user") => self.tool_results(frame, (parent.is_some(), shells), subagents, out),
            _ => {}
        }
    }

    fn tool_results(
        &mut self,
        frame: &Value,
        (child, mut shells): (bool, Option<&mut ShellTasks>),
        subagents: &mut Subagents,
        out: &mut Translation,
    ) {
        let message = &frame["message"];
        inspect_fields(message, "user message", &["role", "content", "id"], out);
        let mut results = blocks(message)
            .filter(|block| block["type"] == "tool_result")
            .peekable();
        let Some(first) = results.next() else { return };
        let metadata = if results.peek().is_none() {
            frame
                .get("toolUseResult")
                .unwrap_or(&frame["tool_use_result"])
        } else {
            &Value::Null
        };
        for block in std::iter::once(first).chain(results) {
            if child {
                self.tools.ensure_result_call(block, out);
            }
            let background = shells
                .as_mut()
                .and_then(|shells| shells.launch_status(block, metadata, &self.tools));
            self.finish_tool(block, metadata, background, subagents, out);
        }
    }

    fn assistant(
        &mut self,
        frame: &Value,
        parent: Option<&str>,
        subagents: &mut Subagents,
        out: &mut Translation,
    ) {
        if self.messages.was_withdrawn(frame) {
            return;
        }
        let message = &frame["message"];
        if let Some(identity) = AssistantFrame::identity(frame, message)
            && !self.assistant_frames.insert(identity)
        {
            return;
        }
        let retracted = self.withdraw(frame, out);
        out.events.extend(
            retracted
                .into_iter()
                .map(|id| ThreadEvent::AnswerRetracted { id }),
        );
        self.messages.remember(frame);
        inspect_fields(message, "assistant message", MESSAGE_FIELDS, out);
        if !frame["error"].is_null() || result::synthetic(message) {
            if !frame["error"].is_null() {
                self.assistant_error = Some(result::ApiFailure::from_assistant(frame));
            }
            out.notices
                .push(Notice::UnknownMessage("provider error assistant"));
            return;
        }
        self.observe_model(message, parent, out);
        let content = message["content"].as_array().map_or(&[][..], Vec::as_slice);
        let mut matched = HashSet::new();
        let positioned = self.stream.positions_match(message, content);
        for (position, block) in content.iter().enumerate() {
            if self.tools.hosted_result(block, out) {
                continue;
            }
            self.stream.complete_text(
                message,
                (block, position as u64, content.len() == 1, positioned),
                &mut matched,
                out,
            );
            if matches!(
                string(block, "type"),
                Some("tool_use" | "server_tool_use" | "mcp_tool_use")
            ) && let Some((id, name)) = self.tools.complete(block, out)
                && tools::is_subagent(&name)
            {
                subagents.announce(&id.0, parent, &block["input"], out);
            }
        }
    }

    pub(super) fn withdraw(&mut self, frame: &Value, out: &mut Translation) -> Vec<String> {
        let ids = self.messages.apply(frame, &mut self.tools, out);
        if !ids.is_empty() {
            self.assistant_error = None;
        }
        self.stream.retract_answers(&ids)
    }

    fn observe_model(&mut self, message: &Value, parent: Option<&str>, out: &mut Translation) {
        if let Some(model) = self.usage.observe(message)
            && parent.is_none()
        {
            out.events.push(ThreadEvent::ThreadModelReported {
                model: model.to_owned(),
            });
        }
    }

    pub(super) fn tool_result(
        &mut self,
        block: &Value,
        subagents: &mut Subagents,
        out: &mut Translation,
    ) {
        self.finish_tool(block, &Value::Null, None, subagents, out);
    }

    fn finish_tool(
        &mut self,
        block: &Value,
        metadata: &Value,
        background: Option<ToolStatus>,
        subagents: &mut Subagents,
        out: &mut Translation,
    ) {
        if let Some((id, failed)) = self.tools.finish(block, metadata, background, out) {
            subagents.tool_result(&id.0, failed, block, metadata, out);
        }
    }
}
