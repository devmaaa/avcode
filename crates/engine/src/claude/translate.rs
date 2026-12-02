//! One Claude Code stdout message in, zero or more thread events out.

mod answer;
mod background;
mod conversation;
mod late;
mod permission;
mod permission_contract;
mod plan;
mod restored;
pub(super) mod result;
mod retracted;
mod schema;
mod status;
mod stream;
mod subagents;
mod tool_output;
mod tools;

use std::collections::{BTreeMap, HashSet};

use self::conversation::Conversation;
use self::schema::{ENVELOPE_FIELDS, inspect_fields};
use self::subagents::Subagents;
use avcode_events::{NativeSubagentItem, StopReason, ThreadEvent, ToolCallId, ToolStatus};
use serde_json::Value;

#[derive(Debug, Default)]
pub(super) struct Translator {
    root: Conversation,
    answer: answer::Answer,
    provider: result::ProviderStatus,
    children: BTreeMap<String, Conversation>,
    permission_requests: HashSet<String>,
    subagents: Subagents,
    status: status::StatusCards,
    shells: background::ShellTasks,
    harness_session: String,
    last_clear: Option<String>,
}

#[derive(Debug, Default)]
pub(super) struct History {
    plan: plan::Plan,
    shells: background::ShellTasks,
    subagents: Subagents,
    children: BTreeMap<String, Conversation>,
}

impl History {
    pub(super) fn reconnect(&mut self) {
        self.children.clear();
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
    description: Result<(), avcode_events::PermissionIssue>,
    extra: Value,
}

impl Translator {
    pub(super) fn with_history(history: History, prompt_id: &str) -> Self {
        let mut translator = Self {
            status: status::StatusCards::new(prompt_id),
            ..Self::default()
        };
        translator.root.tools.plan = history.plan;
        translator.shells = history.shells;
        translator.subagents = history.subagents;
        translator.children = history.children;
        translator
    }

    pub(super) fn session_changed(&mut self, id: &str) {
        if !self.harness_session.is_empty() && self.harness_session != id {
            self.subagents = Subagents::default();
            self.children.clear();
        }
        self.harness_session = id.to_owned();
    }

    pub(super) fn into_history(mut self) -> History {
        self.subagents.retain_known();
        self.children.retain(|id, _| self.subagents.announced(id));
        self.shells.retain_running();
        History {
            plan: self.root.tools.plan,
            shells: self.shells,
            subagents: self.subagents,
            children: self.children,
        }
    }

    pub(super) fn translate(&mut self, message: &Value) -> Translation {
        let mut out = Translation::default();
        inspect_fields(message, "Claude message", ENVELOPE_FIELDS, &mut out);
        if !message["parent_tool_use_id"].is_null() && parent_tool(message).is_none() {
            out.notices.push(Notice::MissingData("parent tool call id"));
            if message["type"] == "control_request" {
                self.permission(message, &mut out);
            }
            return out;
        }
        match string(message, "type") {
            Some("system") => self.system(message, &mut out),
            Some("conversation_reset") if parent_tool(message).is_none() => {
                self.reset_conversation(message, &mut out);
            }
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

    fn reset_conversation(&mut self, frame: &Value, out: &mut Translation) {
        let Some(id) = string(frame, "new_conversation_id")
            .filter(|id| crate::thread_log::bounded_harness_id(id))
        else {
            out.notices.push(Notice::MissingData("new conversation id"));
            return;
        };
        if self.last_clear.as_deref() == Some(id) {
            return;
        }
        self.last_clear = Some(id.into());
        self.root = Conversation::default();
        out.events.extend(self.shells.disconnect());
        self.children.clear();
        self.subagents = Subagents::default();
        self.answer = answer::Answer::default();
        self.provider = result::ProviderStatus::default();
        out.events.push(ThreadEvent::HarnessConversationCleared);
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
        let stable = string(frame, "agent_id").and_then(|id| self.subagents.task_owner(id));
        let reported = parent_tool(frame);
        if stable.is_none() && reported.is_none() && !frame["agent_id"].is_null() {
            out.notices
                .push(Notice::MissingData("native task ownership"));
            return;
        }
        let parent = stable.or(reported).map(str::to_owned);
        let Some(parent) = parent.as_deref() else {
            if self.status.compaction_stream(frame, out) {
                return;
            }
            self.root.translate(
                frame,
                None,
                &mut self.subagents,
                Some(&mut self.shells),
                out,
            );
            for event in &out.events {
                if let ThreadEvent::AnswerRetracted { id } = event {
                    self.answer.retract(std::slice::from_ref(id));
                } else {
                    self.answer.observe(event);
                }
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
        child.translate(frame, Some(&id), &mut self.subagents, None, &mut activity);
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
                    self.root.tool_result(block, &mut self.subagents, out);
                }
            }
        }
    }
}

impl Translator {
    fn system(&mut self, frame: &Value, out: &mut Translation) {
        let root = parent_tool(frame).is_none();
        match string(frame, "subtype") {
            Some("status") if root => self.status.compact_status(frame, out),
            Some("permission_denied") => self.harness_denial(frame, out),
            Some("compact_boundary") if root => self.status.compacted(frame, out),
            Some("model_refusal_fallback") if root => {
                let retracted = self.root.withdraw(frame, out);
                if !retracted.is_empty() {
                    self.answer.retract(&retracted);
                    out.events.push(ThreadEvent::ModelRefusalRetried {
                        retracted,
                        continued: false,
                    });
                }
            }
            Some("model_refusal_fallback") => {
                if let Some(id) = parent_tool(frame).map(|id| self.subagents.resolve(id))
                    && let Some(child) = self.children.get_mut(id)
                {
                    let mut activity = Translation::default();
                    let retracted = child.withdraw(frame, &mut activity);
                    activity.events.extend(
                        retracted
                            .into_iter()
                            .map(|id| ThreadEvent::AnswerRetracted { id }),
                    );
                    out.events.extend(
                        activity
                            .events
                            .into_iter()
                            .map(|event| child_entry(id, event)),
                    );
                }
            }
            Some("init" | "hook_started" | "hook_response" | "status") => {}
            Some("api_retry") if root => {
                if let Some(retry) = self.provider.retry(frame) {
                    self.status.retry(retry, out);
                    out.notices.push(Notice::ApiRetry(retry));
                }
            }
            Some("background_tasks_changed") => {
                self.shells.roster(frame, out);
                self.subagents.background_tasks(frame);
            }
            Some("task_started" | "task_progress" | "task_notification" | "task_updated") => {
                self.shells.report(frame, &self.root.tools, out);
                if let Some(task) =
                    crate::claude::task_completion::TaskCompletion::from_frame(frame)
                    && let Some(event) = self.shells.finish(&task)
                {
                    out.events.push(event);
                }
                let resuming = string(frame, "tool_use_id")
                    .is_some_and(|tool| self.root.tools.is_resuming_agent(tool));
                self.subagents
                    .task(frame, &self.harness_session, resuming, out);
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

    pub(super) fn unfinished_shells(&self) -> Vec<ToolCallId> {
        self.shells.running()
    }

    pub(super) fn cancelling(&mut self) {
        self.status.cancelling();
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
        let (mut reason, mut detail) =
            result::stop(frame, self.root.assistant_error, &self.provider, out);
        if reason == StopReason::Completed
            && let Some(failure) = self.status.failed_command(frame)
        {
            reason = StopReason::Failed;
            detail = Some(failure);
        }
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
