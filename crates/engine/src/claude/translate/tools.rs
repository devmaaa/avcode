//! Claude tool names and inputs become tool calls. The result's tool_use_id
//! identifies the earlier call, even when several tool calls are outstanding.

use std::collections::HashMap;

use avcode_events::{
    Location, ThreadEvent, ToolCall, ToolCallContent, ToolCallId, ToolCallUpdate, ToolKind,
    ToolStatus,
};
use serde_json::Value;

use super::{Notice, Translation, inspect_fields, plan::Plan, string, tool_output};

#[derive(Debug, Default)]
pub(super) struct ToolCalls {
    calls: HashMap<ToolCallId, Call>,
    pub(super) plan: Plan,
}

#[derive(Debug)]
struct Call {
    name: String,
    input: Option<Value>,
    finished: bool,
    asked: bool,
    permission_only: bool,
    declined: bool,
    denial: Option<String>,
    retracted: bool,
}

impl ToolCalls {
    pub(super) fn is_resuming_agent(&self, id: &str) -> bool {
        self.calls
            .get(&ToolCallId::new(id))
            .is_some_and(|call| call.name == "SendMessage")
    }

    pub(super) fn is_shell(&self, id: &str) -> bool {
        self.calls
            .get(&ToolCallId::new(id))
            .is_some_and(|call| call.name == "Bash")
    }

    pub(super) fn contains(&self, id: &ToolCallId) -> bool {
        self.calls.contains_key(id)
    }

    /// The control envelope may identify a question before the tool is announced.
    pub(super) fn remember_question(&mut self, id: ToolCallId) {
        self.calls.entry(id).or_insert_with(|| Call {
            name: "AskUserQuestion".into(),
            input: None,
            finished: true,
            asked: true,
            permission_only: false,
            declined: false,
            denial: None,
            retracted: false,
        });
    }

    pub(super) fn progress(&self, frame: &Value) -> Option<ThreadEvent> {
        let id = ToolCallId::new(string(frame, "tool_use_id")?);
        let call = self.calls.get(&id)?;
        if call.finished
            || string(frame, "tool_name") != Some(call.name.as_str())
            || kind(&call.name) != ToolKind::Execute
        {
            return None;
        }
        let elapsed = frame["elapsed_time_seconds"].as_f64()?.round();
        if elapsed < 0.0 {
            return None;
        }
        let unit = if elapsed == 1.0 { "second" } else { "seconds" };
        Some(ThreadEvent::ToolCallUpdate(
            ToolCallUpdate::new(id)
                .status(ToolStatus::InProgress)
                .content(vec![ToolCallContent::Text {
                    text: format!("Running for {elapsed:.0} {unit}."),
                }]),
        ))
    }

    pub(super) fn ensure_result_call(&mut self, block: &Value, out: &mut Translation) {
        if let Some(id) = string(block, "tool_use_id").filter(|id| !id.is_empty()) {
            self.announce(ToolCallId::new(id), "Tool call", None, out);
        }
    }

    pub(super) fn start(&mut self, block: &Value, out: &mut Translation) -> Option<ToolCallId> {
        let (id, name) = tool_identity(block, out)?;
        let input = block
            .get("input")
            .filter(|input| input.as_object().is_some_and(|object| !object.is_empty()));
        self.restart_if(&id, |call| {
            !call.permission_only || call.finished || call.name != name
        });
        self.announce(id.clone(), name, input, out);
        if let Some(call) = self.calls.get_mut(&id) {
            call.permission_only = false;
        }
        Some(id)
    }

    pub(super) fn complete(
        &mut self,
        block: &Value,
        out: &mut Translation,
    ) -> Option<(ToolCallId, String)> {
        let (id, name) = tool_identity(block, out)?;
        let input = block.get("input").filter(|input| input.is_object());
        self.restart_if(&id, |call| {
            call.name != name
                || call.retracted
                || (call.finished && input.is_some() && call.input.as_ref() != input)
        });
        self.announce(id.clone(), name, input, out);
        if let Some(call) = self.calls.get_mut(&id) {
            call.permission_only = false;
        }
        Some((id, name.to_owned()))
    }

    fn restart_if(&mut self, id: &ToolCallId, replaces: impl FnOnce(&Call) -> bool) {
        if self.calls.get(id).is_some_and(replaces) {
            self.calls.remove(id);
        }
    }

    fn announce(
        &mut self,
        id: ToolCallId,
        name: &str,
        input: Option<&Value>,
        out: &mut Translation,
    ) {
        let input = input.filter(|_| name != "AskUserQuestion");
        if self.calls.contains_key(&id) {
            if let Some(input) = input {
                self.set_input(&id, input, out);
            }
            return;
        }
        let mut call = ToolCall::new(
            id.clone(),
            title(name, input.unwrap_or(&Value::Null)),
            kind(name),
        );
        if let Some(input) = input {
            call.locations = locations(input);
            call.raw_input = Some(input.to_string());
        }
        self.calls.insert(
            id,
            Call {
                name: name.to_owned(),
                input: input.cloned(),
                finished: false,
                asked: false,
                permission_only: false,
                declined: false,
                denial: None,
                retracted: false,
            },
        );
        out.events.push(ThreadEvent::ToolCall(call));
    }

    pub(super) fn needs_input(&self, id: &ToolCallId) -> bool {
        self.calls
            .get(id)
            .is_some_and(|call| call.name != "AskUserQuestion" && call.input.is_none())
    }

    pub(super) fn set_input(&mut self, id: &ToolCallId, input: &Value, out: &mut Translation) {
        let Some(call) = self.calls.get_mut(id) else {
            return;
        };
        if call.input.as_ref() == Some(input) {
            return;
        }
        call.input = Some(input.clone());
        let mut update = ToolCallUpdate::new(id.clone());
        update.title = Some(title(&call.name, input));
        update.locations = Some(locations(input));
        update.raw_input = Some(input.to_string());
        out.events.push(ThreadEvent::ToolCallUpdate(update));
    }

    pub(super) fn permission_tool(
        &mut self,
        request: &Value,
        request_id: &str,
        out: &mut Translation,
    ) -> Option<ToolCallId> {
        let Some(name) = string(request, "tool_name").filter(|name| !name.is_empty()) else {
            out.notices
                .push(Notice::MissingData("permission tool name"));
            return None;
        };
        let input = &request["input"];
        let id = string(request, "tool_use_id")
            .filter(|id| !id.is_empty())
            .map(ToolCallId::new)
            .or_else(|| self.matching_call(name, input))
            .unwrap_or_else(|| ToolCallId::new(format!("avcode-permission-{request_id}")));
        self.restart_if(&id, |call| call.finished || call.name != name);
        let existing = self.calls.contains_key(&id);
        self.announce(id.clone(), name, Some(input), out);
        if let Some(call) = self.calls.get_mut(&id) {
            call.asked = true;
            call.permission_only |= !existing;
        }
        let mut update = ToolCallUpdate::new(id.clone());
        let mut scope = permission_paths(request).peekable();
        if scope.peek().is_some() {
            let mut paths = locations(input);
            for path in scope.take(32) {
                if !paths.iter().any(|location| location.path == path) {
                    paths.push(Location {
                        path: path.to_owned(),
                        line: None,
                    });
                }
            }
            update.locations = Some(paths);
        }
        update.title = string(request, "title")
            .filter(|title| !title.trim().is_empty())
            .map(short_label);
        if let Some(reason) =
            string(request, "decision_reason").filter(|reason| !reason.trim().is_empty())
        {
            update.content = Some(vec![ToolCallContent::Text {
                text: format!("Claude Code's reason: {reason}"),
            }]);
        }
        if update.locations.is_some() || update.title.is_some() || update.content.is_some() {
            out.events.push(ThreadEvent::ToolCallUpdate(update));
        }
        Some(id)
    }

    pub(super) fn is_permission_tool(&self, block: &Value) -> bool {
        string(block, "tool_use_id")
            .and_then(|id| self.calls.get(&ToolCallId::new(id)))
            .is_some_and(|call| call.asked)
    }

    pub(super) fn finish_permission(
        &mut self,
        id: &ToolCallId,
        status: ToolStatus,
    ) -> Option<ThreadEvent> {
        let call = self.calls.get_mut(id)?;
        if !call.permission_only {
            return None;
        }
        finish_unreported(id, call, status)
    }

    pub(super) fn decline(&mut self, id: &ToolCallId) -> Option<ThreadEvent> {
        let call = self.calls.get_mut(id)?;
        if call.finished || std::mem::replace(&mut call.declined, true) {
            return None;
        }
        Some(ThreadEvent::ToolCallUpdate(
            ToolCallUpdate::new(id.clone()).status(ToolStatus::Declined),
        ))
    }

    pub(super) fn retract(&mut self, id: &ToolCallId) -> Option<ThreadEvent> {
        let call = self.calls.get_mut(id)?;
        let event = finish_unreported(id, call, ToolStatus::Stopped)?;
        call.retracted = true;
        Some(event)
    }

    fn matching_call(&self, name: &str, input: &Value) -> Option<ToolCallId> {
        let mut matches = self.calls.iter().filter(|(_, call)| {
            !call.finished && call.name == name && call.input.as_ref() == Some(input)
        });
        let (id, _) = matches.next()?;
        matches.next().is_none().then(|| id.clone())
    }

    pub(super) fn finish(
        &mut self,
        block: &Value,
        metadata: &Value,
        background: Option<ToolStatus>,
        out: &mut Translation,
    ) -> Option<(ToolCallId, bool)> {
        inspect_fields(
            block,
            "tool result",
            &["type", "tool_use_id", "is_error", "content"],
            out,
        );
        let Some(id) = string(block, "tool_use_id")
            .filter(|id| !id.is_empty())
            .map(ToolCallId::new)
        else {
            out.notices.push(Notice::MissingData("tool result id"));
            return None;
        };
        let Some(call) = self.calls.get_mut(&id) else {
            out.notices
                .push(Notice::MissingData("tool call for result"));
            return None;
        };
        if call.finished {
            return None;
        }
        call.finished = true;
        let failed = call.declined
            || block["is_error"] == true
            || hosted_error(&block["content"], 4, &mut 64)
            || kind(&call.name) == ToolKind::Execute
                && (metadata["interrupted"] == true
                    || tool_output::exit_code(metadata).is_some_and(|code| code != 0));
        let status = if call.declined && failed {
            ToolStatus::Declined
        } else if metadata["interrupted"] == true {
            ToolStatus::Stopped
        } else if failed {
            ToolStatus::Failed
        } else {
            background.unwrap_or(ToolStatus::Completed)
        };
        let mut update = ToolCallUpdate::new(id.clone()).status(status);
        if call.name == "AskUserQuestion" {
            out.events.push(ThreadEvent::ToolCallUpdate(update));
            return Some((id, failed));
        }
        let content = block.get("content");
        update.raw_output = content.and_then(tool_output::raw);
        update.content = Some(tool_output::content(
            &call.name,
            call.input.as_ref(),
            content,
            metadata,
            failed,
        ));
        if let Some(reason) = &call.denial
            && let Some(content) = update.content.as_mut()
        {
            content.insert(
                0,
                ToolCallContent::Text {
                    text: reason.clone(),
                },
            );
        }
        out.events.push(ThreadEvent::ToolCallUpdate(update));
        if !failed && let Some(input) = &call.input {
            self.plan.apply(
                &call.name,
                input,
                content.unwrap_or(&Value::Null),
                metadata,
                out,
            );
        }
        Some((id, failed))
    }

    pub(super) fn harness_denial(&mut self, frame: &Value) -> Option<ThreadEvent> {
        let id = ToolCallId::new(string(frame, "tool_use_id")?);
        let call = self.calls.get_mut(&id)?;
        if call.denial.is_some() || string(frame, "tool_name") != Some(call.name.as_str()) {
            return None;
        }
        let reason = [
            "decision_reason",
            "message",
            "reason",
            "decision_reason_type",
        ]
        .into_iter()
        .find_map(|field| crate::question_form::bounded_text(&frame[field], 1024))
        .unwrap_or_else(|| "Claude Code denied permission.".into());
        call.declined = true;
        call.denial = Some(reason.clone());
        Some(ThreadEvent::ToolCallUpdate(
            ToolCallUpdate::new(id)
                .status(ToolStatus::Declined)
                .content(vec![ToolCallContent::Text { text: reason }]),
        ))
    }

    pub(super) fn hosted_result(&mut self, block: &Value, out: &mut Translation) -> bool {
        let name = match string(block, "type") {
            Some("web_search_tool_result") => "web_search",
            Some("web_fetch_tool_result") => "web_fetch",
            Some("mcp_tool_result") => "MCP tool",
            Some("bash_code_execution_tool_result") => "bash_code_execution",
            Some("code_execution_tool_result") => "code_execution",
            Some("text_editor_code_execution_tool_result") => "text_editor_code_execution",
            Some("advisor_tool_result") => "advisor",
            Some("tool_search_tool_result") => "tool_search",
            _ => return false,
        };
        if let Some(id) =
            string(block, "tool_use_id").filter(|id| crate::thread_log::bounded_harness_id(id))
        {
            self.announce(ToolCallId::new(id), name, None, out);
            if !block["content"].is_null() || block["is_error"] == true {
                self.finish(block, &Value::Null, None, out);
            }
        } else {
            out.notices
                .push(Notice::MissingData("hosted tool result id"));
        }
        true
    }
}

fn hosted_error(content: &Value, depth: u8, remaining: &mut usize) -> bool {
    if depth == 0 || *remaining == 0 {
        return false;
    }
    *remaining -= 1;
    if matches!(
        string(content, "type"),
        Some(
            "web_search_tool_result_error"
                | "web_fetch_tool_result_error"
                | "bash_code_execution_tool_result_error"
                | "code_execution_tool_result_error"
                | "text_editor_code_execution_tool_result_error"
                | "advisor_tool_result_error"
                | "tool_search_tool_result_error"
        )
    ) {
        return true;
    }
    if let Some(blocks) = content.as_array() {
        return blocks
            .iter()
            .take(64)
            .any(|block| hosted_error(block, depth - 1, remaining));
    }
    content
        .get("content")
        .is_some_and(|nested| hosted_error(nested, depth - 1, remaining))
}

pub(super) fn permission_paths(request: &Value) -> impl Iterator<Item = &str> {
    string(request, "blocked_path")
        .into_iter()
        .chain(
            request["permission_suggestions"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|change| change["type"] == "addDirectories")
                .flat_map(|change| change["directories"].as_array().into_iter().flatten())
                .filter_map(Value::as_str),
        )
        .filter(|path| !path.trim().is_empty())
}

fn finish_unreported(id: &ToolCallId, call: &mut Call, status: ToolStatus) -> Option<ThreadEvent> {
    if call.finished {
        return None;
    }
    call.finished = true;
    if call.declined {
        return None;
    }
    Some(ThreadEvent::ToolCallUpdate(
        ToolCallUpdate::new(id.clone()).status(status),
    ))
}

fn tool_identity<'a>(block: &'a Value, out: &mut Translation) -> Option<(ToolCallId, &'a str)> {
    match (string(block, "id"), string(block, "name")) {
        (Some(id), Some(name)) if crate::thread_log::bounded_harness_id(id) && !name.is_empty() => {
            Some((ToolCallId::new(id), name))
        }
        _ => {
            out.notices
                .push(Notice::MissingData("tool call id or name"));
            None
        }
    }
}

pub(super) fn is_subagent(name: &str) -> bool {
    matches!(name, "Agent" | "Task")
}

pub(super) fn kind(name: &str) -> ToolKind {
    match name {
        "Read" | "NotebookRead" => ToolKind::Read,
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => ToolKind::Edit,
        "Glob" | "Grep" | "ToolSearch" => ToolKind::Search,
        "Bash" | "PowerShell" => ToolKind::Execute,
        "WebFetch" | "WebSearch" | "web_search" => ToolKind::Fetch,
        "TodoWrite" | "TaskCreate" | "TaskUpdate" | "TaskList" => ToolKind::Think,
        "EnterPlanMode" | "ExitPlanMode" => ToolKind::SwitchMode,
        _ => ToolKind::Other,
    }
}

fn title(name: &str, input: &Value) -> String {
    let fields: &[&str] = match name {
        "Bash" | "PowerShell" => &["description", "command"],
        "Grep" | "Glob" => &["pattern"],
        "WebFetch" => &["url"],
        "WebSearch" | "web_search" | "ToolSearch" => &["query"],
        "Agent" | "Task" => &["description"],
        _ => &["file_path", "notebook_path", "path"],
    };
    let name = short_label(name);
    fields
        .iter()
        .find_map(|key| string(input, key))
        .filter(|value| !value.trim().is_empty())
        .map_or_else(
            || name.clone(),
            |value| format!("{name} {}", short_label(value)),
        )
}

fn short_label(text: &str) -> String {
    let line = text.lines().next().unwrap_or_default();
    match line.char_indices().nth(120) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line.to_owned(),
    }
}

fn locations(input: &Value) -> Vec<Location> {
    ["file_path", "notebook_path", "path"]
        .into_iter()
        .find_map(|key| string(input, key))
        .map(|path| Location {
            path: path.to_owned(),
            line: input["offset"]
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .filter(|n| *n > 0),
        })
        .into_iter()
        .collect()
}

pub(super) fn result_text(content: &Value) -> impl Iterator<Item = &str> {
    content.as_str().into_iter().chain(
        content
            .as_array()
            .into_iter()
            .flatten()
            .filter(|block| string(block, "type") == Some("text"))
            .filter_map(|block| string(block, "text")),
    )
}
