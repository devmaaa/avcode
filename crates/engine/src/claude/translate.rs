//! One Claude Code stdout message in, zero or more thread events out.

mod answer;
mod late;
mod permission;
mod plan;
pub(super) mod result;
mod retracted;
mod schema;
mod status;
mod stream;
mod subagents;
mod tool_output;
mod tools;

use std::collections::{BTreeMap, HashSet};

use avcode_events::{NativeSubagentItem, StopReason, ThreadEvent, ToolCallId, ToolStatus};
use serde_json::Value;
use sha2::{Digest as _, Sha256};

use self::result::UsageState;
use self::schema::{ENVELOPE_FIELDS, MESSAGE_FIELDS, inspect_fields};
use self::stream::Stream;
use self::subagents::Subagents;
use self::tools::ToolCalls;

#[derive(Debug, Default)]
pub(super) struct Translator {
    root: Conversation,
    answer: answer::Answer,
    provider: result::ProviderStatus,
    children: BTreeMap<String, Conversation>,
    permission_requests: HashSet<String>,
    subagents: Subagents,
    status: status::StatusCards,
    retracted: retracted::Messages,
}

#[derive(Debug, Default)]
pub(super) struct History {
    plan: plan::Plan,
    subagents: Subagents,
    children: BTreeMap<String, Conversation>,
}

impl History {
    pub(super) fn clear_background_tasks(&mut self) {
        self.subagents = Subagents::default();
        self.children.clear();
    }
}

#[derive(Debug, Default)]
struct Conversation {
    stream: Stream,
    tools: ToolCalls,
    usage: UsageState,
    assistant_frames: HashSet<AssistantFrame>,
    assistant_error: Option<result::ApiFailure>,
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

#[derive(Debug, Default)]
pub(super) struct Translation {
    pub events: Vec<ThreadEvent>,
    pub notices: Vec<Notice>,
    pub action: Option<Action>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Notice {
    UnknownMessage(&'static str),
    UnknownFields(&'static str),
    MissingData(&'static str),
    DivergingText,
    RepeatedPermission,
    ProviderFailure,
    ApiRetry(result::ApiRetry),
}

impl std::fmt::Display for Notice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownMessage(context) => write!(f, "unknown {context}"),
            Self::UnknownFields(context) => write!(f, "unknown fields in {context}"),
            Self::MissingData(context) => write!(f, "missing or invalid {context}"),
            Self::DivergingText => f.write_str("assistant text differed from its stream"),
            Self::RepeatedPermission => f.write_str("repeated permission request id"),
            Self::ProviderFailure => f.write_str("harness reported a provider failure"),
            Self::ApiRetry(result::ApiRetry {
                attempt,
                total,
                delay,
                status,
            }) => {
                write!(
                    f,
                    "API retry {attempt} of {total} in {delay} ms (HTTP status {status:?})"
                )
            }
        }
    }
}

#[derive(Debug)]
pub(super) enum Action {
    Permission(Permission),
    UnsupportedControl(String),
    Question(super::question::Ask),
    PermissionWithdrawn(String),
    End {
        reason: StopReason,
        detail: Option<crate::driver::DriverError>,
    },
}

#[derive(Debug)]
pub(super) struct Permission {
    pub request_id: String,
    pub tool_call: ToolCallId,
    pub input: Value,
    name: String,
    pub subagent: Option<String>,
    additional_scope: bool,
}

impl Translator {
    pub(super) fn with_history(history: History, prompt_id: &str) -> Self {
        let mut translator = Self {
            status: status::StatusCards::new(prompt_id),
            ..Self::default()
        };
        translator.root.tools.plan = history.plan;
        translator.subagents = history.subagents;
        translator.children = history.children;
        translator
    }

    pub(super) fn into_history(mut self) -> History {
        self.subagents.retain_known();
        self.children.retain(|id, _| self.subagents.announced(id));
        History {
            plan: self.root.tools.plan,
            subagents: self.subagents,
            children: self.children,
        }
    }

    pub(super) fn translate(&mut self, message: &Value) -> Translation {
        let mut out = Translation::default();
        inspect_fields(message, "Claude message", ENVELOPE_FIELDS, &mut out);
        if !message["parent_tool_use_id"].is_null() && parent_tool(message).is_none() {
            out.notices.push(Notice::MissingData("parent tool call id"));
            return out;
        }
        match string(message, "type") {
            Some("system") => self.system(message, &mut out),
            Some("result") if parent_tool(message).is_none() => self.result(message, &mut out),
            Some("control_request") => self.permission(message, &mut out),
            Some("control_cancel_request") => {
                if let Some(id) = string(message, "request_id") {
                    out.action = Some(Action::PermissionWithdrawn(id.to_owned()));
                } else {
                    out.notices
                        .push(Notice::MissingData("withdrawn control request id"));
                }
            }
            Some("rate_limit_event") if parent_tool(message).is_none() => {
                self.provider.rate_limit(message);
            }
            Some("tool_progress") => self.tool_progress(message, &mut out),
            Some("keep_alive") => {}
            Some("assistant" | "stream_event" | "user") => self.conversation(message, &mut out),
            _ => out
                .notices
                .push(Notice::UnknownMessage("Claude message type")),
        }
        out
    }

    fn tool_progress(&self, frame: &Value, out: &mut Translation) {
        let parent = parent_tool(frame).map(|id| self.subagents.resolve(id));
        let tools = match parent {
            Some(id) => match self.children.get(id) {
                Some(child) => &child.tools,
                None => return,
            },
            None => &self.root.tools,
        };
        if let Some(event) = tools.progress(frame) {
            out.events.push(match parent {
                Some(id) => child_entry(id, event),
                None => event,
            });
        }
    }

    fn conversation(&mut self, frame: &Value, out: &mut Translation) {
        if string(frame, "parent_tool_use_id")
            .is_some_and(|id| !id.is_empty() && !crate::thread_log::bounded_harness_id(id))
        {
            return;
        }
        let Some(parent) = parent_tool(frame) else {
            self.retracted.remember(frame);
            self.root.translate(frame, None, &mut self.subagents, out);
            for event in &out.events {
                self.answer.observe(event);
            }
            return;
        };
        let field = if frame["type"] == "stream_event" {
            "event"
        } else {
            "message"
        };
        if !frame[field].is_object() || (field == "message" && !frame[field]["content"].is_array())
        {
            out.notices
                .push(Notice::MissingData("child conversation frame"));
            return;
        }
        let id = self.subagents.resolve(parent).to_owned();
        self.subagents.progress(&id, out);
        let child = self.children.entry(id.clone()).or_default();
        let mut activity = Translation::default();
        child.translate(frame, Some(&id), &mut self.subagents, &mut activity);
        out.events.extend(
            activity
                .events
                .into_iter()
                .map(|event| child_entry(&id, event)),
        );
        out.notices.extend(activity.notices);
        // An earlier request may have had no usable child identity.
        if frame["type"] == "user" {
            for block in blocks(&frame["message"]).filter(|block| block["type"] == "tool_result") {
                if self.root.tools.is_permission_tool(block) {
                    self.root
                        .tool_result(block, &Value::Null, false, &mut self.subagents, out);
                }
            }
        }
    }
}

impl Conversation {
    fn translate(
        &mut self,
        frame: &Value,
        parent: Option<&str>,
        subagents: &mut Subagents,
        out: &mut Translation,
    ) {
        let message = &frame["message"];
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
            Some("user") => {
                inspect_fields(message, "user message", &["role", "content", "id"], out);
                let metadata = frame
                    .get("toolUseResult")
                    .unwrap_or(&frame["tool_use_result"]);
                let metadata = if blocks(message)
                    .filter(|block| block["type"] == "tool_result")
                    .count()
                    == 1
                {
                    metadata
                } else {
                    &Value::Null
                };
                for block in blocks(message) {
                    if string(block, "type") == Some("tool_result") {
                        self.tool_result(block, metadata, parent.is_some(), subagents, out);
                    }
                }
            }
            _ => {}
        }
    }

    fn assistant(
        &mut self,
        frame: &Value,
        parent: Option<&str>,
        subagents: &mut Subagents,
        out: &mut Translation,
    ) {
        let message = &frame["message"];
        if let Some(identity) = AssistantFrame::identity(frame, message)
            && !self.assistant_frames.insert(identity)
        {
            return;
        }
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
            if matches!(string(block, "type"), Some("tool_use" | "server_tool_use"))
                && let Some((id, name)) = self.tools.complete(block, out)
                && tools::is_subagent(&name)
            {
                subagents.announce(&id.0, parent, &block["input"], out);
            }
        }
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

    fn tool_result(
        &mut self,
        block: &Value,
        metadata: &Value,
        partial: bool,
        subagents: &mut Subagents,
        out: &mut Translation,
    ) {
        if partial {
            self.tools.ensure_result_call(block, out);
        }
        if let Some((id, failed)) = self.tools.finish(block, metadata, out) {
            subagents.tool_result(&id.0, failed, block, metadata, out);
        }
    }
}

impl Translator {
    fn system(&mut self, frame: &Value, out: &mut Translation) {
        let root = parent_tool(frame).is_none();
        match string(frame, "subtype") {
            Some("status") if root && frame["status"] == "compacting" => {
                self.status.compacting(out);
            }
            Some("compact_boundary") if root => self.status.compacted(frame, out),
            Some("model_refusal_fallback") if root => {
                let retracted = self.retracted.apply(frame, &mut self.root.tools, out);
                let retracted = self.root.stream.retract_answers(&retracted);
                if !retracted.is_empty() {
                    self.answer.retract(&retracted);
                    self.root.assistant_error = None;
                    out.events.push(ThreadEvent::ModelRefusalRetried {
                        retracted,
                        continued: false,
                    });
                }
            }
            Some("init" | "hook_started" | "hook_response" | "status") => {}
            Some("api_retry") if root => {
                if let Some(retry) = self.provider.retry(frame) {
                    self.status.retry(retry, out);
                    out.notices.push(Notice::ApiRetry(retry));
                }
            }
            Some("background_tasks_changed") => self.subagents.background_tasks(frame),
            Some("task_started" | "task_progress" | "task_notification" | "task_updated") => {
                self.subagents.task(frame, out);
            }
            _ => out.notices.push(Notice::UnknownMessage("system subtype")),
        }
    }

    pub(super) fn decline_tool(
        &mut self,
        tool: &ToolCallId,
        subagent: Option<&str>,
    ) -> Option<ThreadEvent> {
        match subagent {
            Some(id) => self
                .children
                .get_mut(id)?
                .tools
                .decline(tool)
                .map(|event| child_entry(id, event)),
            None => self.root.tools.decline(tool),
        }
    }

    pub(super) fn finish_permission(
        &mut self,
        tool: &ToolCallId,
        subagent: Option<&str>,
        status: ToolStatus,
    ) -> Option<ThreadEvent> {
        if let Some(id) = subagent {
            let event = self
                .children
                .get_mut(id)?
                .tools
                .finish_permission(tool, status)?;
            Some(child_entry(id, event))
        } else {
            self.root.tools.finish_permission(tool, status)
        }
    }

    pub(super) fn unfinished_background(&self) -> Vec<String> {
        self.subagents.unfinished_background()
    }

    pub(super) fn finish(&mut self, reason: StopReason) -> Vec<ThreadEvent> {
        let mut out = Translation::default();
        self.status.settle(reason, &mut out);
        out.events
    }

    fn result(&mut self, frame: &Value, out: &mut Translation) {
        if let Some(usage) = self.root.usage.result(frame, out) {
            out.events.push(ThreadEvent::Usage(usage));
        }
        let (reason, detail) = result::stop(frame, self.root.assistant_error, &self.provider, out);
        self.status.settle(reason, out);
        if reason == StopReason::Completed
            && let Some(suffix) =
                string(frame, "result").and_then(|answer| self.answer.suffix(answer))
        {
            out.events.push(ThreadEvent::MessageChunk {
                text: suffix.to_owned(),
            });
        }
        out.action = Some(Action::End { reason, detail });
    }
}

fn child_entry(id: &str, event: ThreadEvent) -> ThreadEvent {
    if matches!(event, ThreadEvent::Subagent { .. }) {
        return event;
    }
    ThreadEvent::NativeSubagentEntry {
        owning_turn_start: None,
        id: id.to_owned(),
        item: NativeSubagentItem::from_event(event).unwrap_or(NativeSubagentItem::Unknown),
    }
}

fn parent_tool(frame: &Value) -> Option<&str> {
    string(frame, "parent_tool_use_id").filter(|id| crate::thread_log::bounded_harness_id(id))
}

fn blocks(message: &Value) -> impl Iterator<Item = &Value> {
    message["content"].as_array().into_iter().flatten()
}

pub(super) fn string<'a>(message: &'a Value, field: &str) -> Option<&'a str> {
    message.get(field).and_then(Value::as_str)
}

#[cfg(test)]
mod tests;
