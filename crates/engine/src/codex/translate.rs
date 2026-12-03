//! Translates one decoded message into thread events and protocol actions.

mod background;
mod compaction;
mod diffs;
mod hooks;
mod native;
mod permissions;
mod presentation;
mod questions;
mod terminal;
#[cfg(test)]
mod tests;
mod text;
mod tools;

use avcode_events::{
    PlanEntry, PlanEntryPriority, PlanEntryStatus, StopReason, ThreadEvent, ToolCall, ToolCallId,
    ToolKind, ToolStatus, Usage, UsageLimits,
};
use serde_json::Value;

use super::approval::Approval;
use super::error::Failure;
use super::protocol::{Message, RequestId, identity};
use native::Native;
use text::{Text, TextKind};
use tools::Tools;

#[derive(Default)]
pub(super) struct Translation {
    pub(super) events: Vec<ThreadEvent>,
    pub(super) action: Option<Action>,
    pub(super) notice: Option<&'static str>,
    pub(super) tool_progress: bool,
    pub(super) interrupted_children: Vec<String>,
    pub(super) async_questions: Vec<super::async_questions::Update>,
    pub(super) mcp_starts: Vec<McpStart>,
}

pub(super) struct McpStart {
    pub(super) thread: String,
    pub(super) turn: String,
    pub(super) tool: ToolCallId,
}

pub(super) enum Action {
    Approve(Approval),
    Question(super::question::Ask),
    Withdraw {
        id: RequestId,
        thread: String,
    },
    Discard(Value),
    End {
        reason: StopReason,
        failure: Failure,
    },
}

pub(super) struct Translator {
    root: Activity,
    native: Native,
    working_folder: Option<String>,
}

struct Activity {
    thread: String,
    turn: String,
    tools: Tools,
    text: Text,
    failure: Option<Failure>,
    retrying: Option<Failure>,
    startup_failures: u64,
    rate_limits: Option<UsageLimits>,
    compaction: compaction::Compaction,
    background: background::Background,
}

impl Translator {
    pub(super) fn new(thread: String, turn: String) -> Self {
        Self {
            root: Activity::new(thread, turn),
            native: Native::default(),
            working_folder: None,
        }
    }

    pub(super) fn with_working_folder(mut self, folder: &str) -> Self {
        self.working_folder = Some(folder.to_owned());
        self
    }

    pub(super) fn turn_id(&self) -> &str {
        &self.root.turn
    }

    pub(super) fn translate(&mut self, message: Message) -> Translation {
        match message {
            Message::Response { .. } => Translation::default(),
            Message::Request { id, method, params } => self.permission(id, &method, &params),
            Message::Notification { method, params } => self.route(&method, &params),
        }
    }

    pub(super) fn owns_thread(&self, thread: &str) -> bool {
        self.root.thread == thread
    }

    pub(super) fn background_commands(&self) -> Vec<ToolCallId> {
        self.root.background.ids()
    }

    pub(super) fn settle_background(&self) -> Vec<ThreadEvent> {
        self.root.background.settle(&self.root.tools)
    }

    pub(super) fn drain_background(&mut self) -> Vec<ThreadEvent> {
        std::mem::take(&mut self.root.background).settle(&self.root.tools)
    }

    pub(super) fn retire(mut self) -> Self {
        self.root = self.root.retire();
        self
    }
}

impl Activity {
    fn new(thread: String, turn: String) -> Self {
        Self {
            thread,
            turn,
            tools: Tools::default(),
            text: Text::default(),
            failure: None,
            retrying: None,
            startup_failures: 0,
            rate_limits: None,
            compaction: compaction::Compaction::default(),
            background: background::Background::default(),
        }
    }

    fn notification(&mut self, method: &str, params: &Value) -> Translation {
        let result = match method {
            "turn/completed" => self.completion(&params["turn"]),
            "item/started" | "item/completed" => {
                self.item(&params["item"], method == "item/completed")
            }
            "item/agentMessage/delta" => self.text.delta(params, TextKind::Answer),
            "item/reasoning/summaryTextDelta" => self.text.delta(params, TextKind::Summary),
            "item/reasoning/textDelta" => self.text.delta(params, TextKind::Reasoning),
            "item/commandExecution/outputDelta" => self.with_tool(params, |tools, id| {
                tools.output(&id, field(params, "delta"))
            }),
            "item/mcpToolCall/progress" => self.with_tool(params, |tools, id| {
                tools.mcp_progress(id, field(params, "message"))
            }),
            "thread/compacted" => self.compaction.marker(&self.thread, &self.turn),
            "hook/completed" => self.hook_completed(params),
            "item/fileChange/patchUpdated" => {
                self.with_tool(params, |tools, id| tools.patch(id, params))
            }
            "item/plan/delta" => self.with_tool(params, |tools, id| {
                tools.plan(id, field(params, "delta"), false)
            }),
            "item/autoApprovalReview/completed" => self.review(params),
            "model/rerouted" => self.reroute(params),
            "turn/plan/updated" => plan(&params["plan"]),
            "thread/tokenUsage/updated" => usage(&params["tokenUsage"]),
            "error" => self.error(params),
            "turn/started"
            | "turn/diff/updated"
            | "item/autoApprovalReview/started"
            | "item/fileChange/outputDelta"
            | "item/reasoning/summaryPartAdded" => Translation::default(),
            _ => Translation::notice("ignored an unrecognized app-server notification"),
        };
        result.fields(
            params,
            &[
                "threadId",
                "turnId",
                "turn",
                "item",
                "itemId",
                "delta",
                "summaryIndex",
                "contentIndex",
                "plan",
                "explanation",
                "tokenUsage",
                "error",
                "willRetry",
                "diff",
                "reviewId",
                "targetItemId",
                "review",
                "decisionSource",
                "action",
                "startedAtMs",
                "completedAtMs",
                "fromModel",
                "toModel",
                "reason",
                "message",
                "run",
            ],
        )
    }

    fn owns(&self, params: &Value) -> bool {
        identity(params, "threadId") == Some(&self.thread)
            && activity_turn(params) == Some(&self.turn)
    }

    fn with_tool(
        &mut self,
        params: &Value,
        apply: impl FnOnce(&mut Tools, ToolCallId) -> Translation,
    ) -> Translation {
        identity(params, "itemId").map_or_else(
            || Translation::notice("ignored an update without an item id"),
            |item| apply(&mut self.tools, tool_id(&self.thread, &self.turn, item)),
        )
    }

    fn item(&mut self, value: &Value, finished: bool) -> Translation {
        let Some(id) = identity(value, "id") else {
            return Translation::notice("ignored a thread item without an id");
        };
        let kind = field(value, "type");
        if kind == "commandExecution" {
            let id = tool_id(&self.thread, &self.turn, id);
            if !self.background.matches_process(&id, value) {
                return Translation::notice("ignored a completion for a different command process");
            }
            self.background.track(id, value, finished);
        }
        let mut result = match kind {
            "contextCompaction" => {
                self.compaction
                    .item(tool_id(&self.thread, &self.turn, id), value, finished)
            }
            "agentMessage" if finished => self.completed_message(id, value),
            "reasoning" if finished => self.text.final_reasoning(id, value),
            "plan" if finished => self.tools.plan(
                tool_id(&self.thread, &self.turn, id),
                field(value, "text"),
                true,
            ),
            "agentMessage" | "reasoning" | "plan" | "userMessage" | "hookPrompt"
            | "subAgentActivity" => Translation::default(),
            _ => self
                .tools
                .item(tool_id(&self.thread, &self.turn, id), value, finished),
        };
        if !finished && kind == "mcpToolCall" {
            result.mcp_starts.push(McpStart {
                thread: self.thread.clone(),
                turn: self.turn.clone(),
                tool: tool_id(&self.thread, &self.turn, id),
            });
        }
        result.fields(value, ITEM_FIELDS)
    }

    fn review(&mut self, params: &Value) -> Translation {
        let Some(id) = identity(params, "targetItemId") else {
            return Translation::default();
        };
        self.tools
            .review(tool_id(&self.thread, &self.turn, id), &params["review"])
    }

    fn reroute(&self, params: &Value) -> Translation {
        let (Some(from), Some(to)) = (identity(params, "fromModel"), identity(params, "toModel"))
        else {
            return Translation::notice("ignored an incomplete Codex model reroute");
        };
        let mut out = self.notice_call(
            "model-reroute",
            format!(
                "Codex switched from {} to {} for this turn",
                presentation::bounded(from),
                presentation::bounded(to)
            ),
        );
        out.events
            .push(ThreadEvent::TurnModelRerouted { model: to.into() });
        out
    }

    fn notice_call(&self, id: &str, title: impl Into<String>) -> Translation {
        let mut call = ToolCall::new(
            tool_id(&self.thread, &self.turn, id),
            title,
            ToolKind::Other,
        );
        call.status = ToolStatus::Completed;
        Translation::with(ThreadEvent::ToolCall(call))
    }

    fn mcp_startup_failed(&mut self, params: &Value) -> Translation {
        self.startup_failures += 1;
        let name = presentation::bounded(field(params, "name"));
        self.notice_call(
            &format!("startup-{}", self.startup_failures),
            format!("Codex could not start MCP server {name}"),
        )
    }

    fn rate_limits(&mut self, params: &Value) -> Translation {
        let limits = &params["rateLimits"];
        // A quota alias's display model does not establish which bucket this
        // turn is metered against.
        if !limits.is_object() || (!limits["limitId"].is_null() && limits["limitId"] != "codex") {
            return Translation::default();
        }
        let windows = presentation::limit_windows(limits);
        if self.rate_limits.as_ref() == Some(&windows) {
            return Translation::default();
        }
        self.rate_limits = Some(windows.clone());
        Translation::with(ThreadEvent::UsageLimits(windows))
    }

    fn error(&mut self, params: &Value) -> Translation {
        let failure = Failure::protocol(&params["error"]);
        if params["willRetry"].as_bool() != Some(true) {
            if failure != Failure::Other || self.failure.is_none() {
                self.failure = Some(failure);
            }
            return Translation::notice("received a terminal turn error notification");
        }
        if self.retrying == Some(failure) {
            return Translation::default();
        }
        self.retrying = Some(failure);
        let title = match failure {
            Failure::Limit => "Codex hit a rate limit and is retrying",
            Failure::StreamDisconnected | Failure::ProviderUnavailable => {
                "Codex is reconnecting to its provider"
            }
            _ => return Translation::notice("received a retryable turn error notification"),
        };
        self.notice_call(title, title)
    }

    fn completion(&mut self, turn: &Value) -> Translation {
        let mut failure = Failure::protocol(&turn["error"]);
        if failure == Failure::Other {
            failure = self.failure.unwrap_or_default();
        }
        let reason = match field(turn, "status") {
            "completed" if self.failure.is_some() || !turn["error"].is_null() => {
                failure.stop_reason()
            }
            "completed" => StopReason::Completed,
            "interrupted" => StopReason::Cancelled,
            "failed" => failure.stop_reason(),
            "inProgress" | "" => {
                return Translation::notice("ignored an incomplete turn completion");
            }
            _ => StopReason::Unknown,
        };
        let mut result = Translation::action(Action::End { reason, failure });
        for item in turn["items"].as_array().into_iter().flatten() {
            if matches!(
                field(item, "type"),
                "agentMessage" | "reasoning" | "plan" | "contextCompaction"
            ) || matches!(
                field(item, "status"),
                "completed" | "declined" | "failed" | "interrupted"
            ) {
                result.append(self.item(item, true));
            } else if item["type"] == "commandExecution"
                && item["status"] == "inProgress"
                && let Some(id) = identity(item, "id")
            {
                let id = tool_id(&self.thread, &self.turn, id);
                self.background.track(id.clone(), item, false);
                result.append(self.tools.command_snapshot(id, item));
            }
        }
        result.append(self.compaction.finish(reason));
        result.append(self.text.finish());
        let background = if reason == StopReason::Cancelled {
            Vec::new()
        } else {
            self.background.ids()
        };
        result.append(
            self.tools
                .finish_output(crate::tool_settlement::status_on_end(reason), &background),
        );
        if matches!(
            reason,
            StopReason::ContextWindowExceeded | StopReason::Refusal
        ) {
            result.append(self.notice_call("terminal-error", failure.message()));
        }
        result
    }
}

impl Translation {
    fn append(&mut self, other: Self) {
        self.events.extend(other.events);
        self.tool_progress |= other.tool_progress;
        self.interrupted_children.extend(other.interrupted_children);
        self.async_questions.extend(other.async_questions);
        self.mcp_starts.extend(other.mcp_starts);
        self.notice = self.notice.or(other.notice);
    }

    fn action(action: Action) -> Self {
        Self {
            action: Some(action),
            ..Self::default()
        }
    }

    fn with(event: ThreadEvent) -> Self {
        Self {
            events: vec![event],
            ..Self::default()
        }
    }

    fn notice(notice: &'static str) -> Self {
        Self {
            notice: Some(notice),
            ..Self::default()
        }
    }

    fn fields(mut self, value: &Value, allowed: &[&str]) -> Self {
        if self.notice.is_none()
            && value
                .as_object()
                .is_some_and(|fields| fields.keys().any(|key| !allowed.contains(&key.as_str())))
        {
            self.notice = Some("ignored unrecognized fields in an app-server payload");
        }
        self
    }
}

pub(super) fn can_arrive_before_reply(message: &Message, thread: &str) -> bool {
    match message {
        Message::Request { .. } => true,
        Message::Notification { method, params } => {
            method == "account/rateLimits/updated"
                || method == "serverRequest/resolved"
                || method == "thread/started"
                || native::child_method(method)
                || identity(params, "threadId") == Some(thread)
        }
        Message::Response { .. } => false,
    }
}

fn activity_turn(params: &Value) -> Option<&str> {
    identity(params, "turnId").or_else(|| identity(&params["turn"], "id"))
}

pub(super) fn tool_id(thread: &str, turn: &str, item: &str) -> ToolCallId {
    // Prefix with lengths so ids remain distinct across turns and resets.
    ToolCallId::new(format!(
        "{}:{thread}{}:{turn}{item}",
        thread.len(),
        turn.len()
    ))
}

fn field<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

fn plan(value: &Value) -> Translation {
    let Some(steps) = value.as_array() else {
        return Translation::notice("ignored a plan without steps");
    };
    let entries = steps
        .iter()
        .filter_map(|step| {
            let content = identity(step, "step")?.into();
            let status = match field(step, "status") {
                "pending" => PlanEntryStatus::Pending,
                "inProgress" => PlanEntryStatus::InProgress,
                "completed" => PlanEntryStatus::Completed,
                _ => PlanEntryStatus::Unknown,
            };
            Some(PlanEntry {
                content,
                status,
                priority: PlanEntryPriority::Medium,
            })
        })
        .collect();
    Translation::with(ThreadEvent::Plan { entries })
}

fn usage(value: &Value) -> Translation {
    let last = &value["last"];
    let total = &value["total"];
    let usage = Usage {
        input_tokens: total["inputTokens"].as_u64(),
        output_tokens: total["outputTokens"].as_u64(),
        total_tokens: None,
        context_used: last["totalTokens"].as_u64(),
        context_size: value["modelContextWindow"].as_u64(),
    };
    if usage == Usage::default() {
        return Translation::notice("ignored an empty token usage update");
    }
    Translation::with(ThreadEvent::Usage(usage))
}

const ITEM_FIELDS: &[&str] = &[
    "id",
    "type",
    "startedAtMs",
    "completedAtMs",
    "status",
    "text",
    "summary",
    "content",
    "clientId",
    "phase",
    "memoryCitation",
    "delivery",
    "moderation",
    "questions",
    "fragments",
    "pluginId",
    "scriptPath",
    "command",
    "cwd",
    "processId",
    "source",
    "commandActions",
    "aggregatedOutput",
    "exitCode",
    "durationMs",
    "changes",
    "server",
    "tool",
    "environmentId",
    "arguments",
    "appContext",
    "mcpAppUi",
    "mcpAppResourceUri",
    "readOnlyHint",
    "result",
    "error",
    "namespace",
    "contentItems",
    "success",
    "senderThreadId",
    "receiverThreadIds",
    "prompt",
    "model",
    "reasoningEffort",
    "agentsStates",
    "agentThreadId",
    "agentPath",
    "kind",
    "query",
    "action",
    "results",
    "path",
    "savedPath",
    "revisedPrompt",
    "failure",
    "review",
    "name",
    "output",
];
