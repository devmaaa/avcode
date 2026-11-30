//! Translates app-server items and their updates into tool calls.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use avcode_events::{
    Location, ThreadEvent, ToolCall, ToolCallContent, ToolCallId, ToolCallUpdate, ToolKind,
    ToolStatus,
};
use serde_json::{Value, json};

use crate::driver::PermissionDetails;
use crate::permission_target as target;

use super::super::approval::Kind;
use super::super::protocol::identity;
use super::diffs;
use super::terminal::Terminal;
use super::{Translation, field, presentation};

const MAX_GRANT_COMMAND_BYTES: usize = 4096;

#[derive(Default)]
pub(super) struct Tools {
    announced: HashSet<ToolCallId>,
    settled: HashSet<ToolCallId>,
    active: HashMap<ToolCallId, usize>,
    next_order: usize,
    commands: HashMap<ToolCallId, CommandOutput>,
    pending_edits: HashMap<ToolCallId, Vec<String>>,
    plans: HashMap<ToolCallId, String>,
    denied: HashMap<ToolCallId, String>,
}

#[derive(Default)]
struct CommandOutput {
    terminal: Terminal,
    actions: Vec<ToolCallContent>,
}

impl Tools {
    pub(super) fn item(&mut self, id: ToolCallId, item: &Value, finished: bool) -> Translation {
        if self.settled.contains(&id) {
            return Translation::default();
        }
        let Some(mut call) = describe(id.clone(), item) else {
            return Translation::notice("ignored an unrecognized thread item type");
        };
        call.status = status(item, finished);
        if field(item, "type") == "fileChange" {
            self.track_edits(&id, &item["changes"], finished);
        }
        call.content = match field(item, "type") {
            "commandExecution" => self.command(&id, item, finished),
            "fileChange" => diffs::changes(&item["changes"]).0,
            "webSearch" => presentation::search_results(&item["results"]),
            "imageGeneration" => presentation::image_result(item),
            "dynamicToolCall" => presentation::dynamic_result(&item["contentItems"]),
            _ => generic_content(item),
        };
        if let Some(reason) = self.denied.get(&id) {
            call.status = ToolStatus::Failed;
            call.content.push(ToolCallContent::Text {
                text: reason.clone(),
            });
        }
        if let Some(exit_code) = item["exitCode"].as_i64() {
            call.raw_output = Some(json!({ "exitCode": exit_code }).to_string());
        }
        if call.status.is_finished() {
            self.active.remove(&id);
            self.settled.insert(id.clone());
        } else {
            self.track_open(&id);
        }
        let event = if self.announced.insert(id) {
            ThreadEvent::ToolCall(call)
        } else {
            ThreadEvent::ToolCallUpdate(update(call))
        };
        Translation::with(event)
    }

    pub(super) fn output(&mut self, id: ToolCallId, delta: &str) -> Translation {
        if delta.is_empty() || self.settled.contains(&id) || self.denied.contains_key(&id) {
            return Translation::default();
        }
        let mut result = Translation::default();
        self.ensure(&id, "Run command", ToolKind::Execute, &mut result);
        let output = self.commands.entry(id.clone()).or_default();
        output.terminal.push(delta);
        result.events.push(ThreadEvent::ToolCallUpdate(
            ToolCallUpdate::new(id)
                .status(ToolStatus::InProgress)
                .content(output.content(None)),
        ));
        result
    }

    fn command(&mut self, id: &ToolCallId, item: &Value, finished: bool) -> Vec<ToolCallContent> {
        let mut output = self.commands.remove(id).unwrap_or_default();
        if item["commandActions"].is_array() {
            output.actions = presentation::command_actions(&item["commandActions"]);
        }
        if let Some(aggregate) = item["aggregatedOutput"]
            .as_str()
            .filter(|text| !text.is_empty())
        {
            output.terminal = Terminal::default();
            output.terminal.push(aggregate);
        }
        let exit_code = finished.then(|| item["exitCode"].as_i64()).flatten();
        let mut content = output.content(exit_code);
        if !finished {
            self.commands.insert(id.clone(), output);
        } else if let Some(code) = exit_code {
            content.push(ToolCallContent::Text {
                text: format!("Exit status {code}"),
            });
        }
        content
    }

    pub(super) fn patch(&mut self, id: ToolCallId, changes: &Value) -> Translation {
        if self.settled.contains(&id) {
            return Translation::default();
        }
        self.track_edits(&id, changes, false);
        let (content, locations) = diffs::changes(changes);
        let mut result = Translation::default();
        self.ensure(&id, "Edit files", ToolKind::Edit, &mut result);
        let mut update = ToolCallUpdate::new(id).content(content);
        update.locations = Some(locations);
        update.raw_input = diffs::raw_patch(changes);
        result.events.push(ThreadEvent::ToolCallUpdate(update));
        result
    }

    pub(super) fn plan(&mut self, id: ToolCallId, text: &str, finished: bool) -> Translation {
        if self.settled.contains(&id)
            || (text.is_empty() && (!finished || !self.plans.contains_key(&id)))
        {
            return Translation::default();
        }
        let mut result = Translation::default();
        self.ensure(&id, "Proposed plan", ToolKind::Think, &mut result);
        let draft = self.plans.entry(id.clone()).or_default();
        if finished && !text.is_empty() {
            draft.clear();
        }
        const DRAFT_BYTES: usize = 16 * 1024;
        let available = DRAFT_BYTES.saturating_sub(draft.len()).min(text.len());
        draft.push_str(&text[..text.floor_char_boundary(available)]);
        let mut update = ToolCallUpdate::new(id.clone()).content(vec![ToolCallContent::Text {
            text: draft.clone(),
        }]);
        if finished {
            update.status = Some(ToolStatus::Completed);
            self.active.remove(&id);
            self.plans.remove(&id);
            self.settled.insert(id);
        } else {
            update.status = Some(ToolStatus::InProgress);
        }
        result.events.push(ThreadEvent::ToolCallUpdate(update));
        result
    }

    pub(super) fn review(&mut self, id: ToolCallId, review: &Value) -> Translation {
        if review["status"] != "denied" || self.denied.contains_key(&id) {
            return Translation::default();
        }
        let rationale = identity(review, "rationale").map_or_else(
            || "Codex automatic review denied this tool call.".into(),
            |text| {
                format!(
                    "Codex automatic review denied this tool call. {}",
                    presentation::bounded(text)
                )
            },
        );
        self.denied.insert(id.clone(), rationale.clone());
        let mut result = Translation::default();
        self.ensure(&id, "Codex automatic review", ToolKind::Other, &mut result);
        self.active.remove(&id);
        result.events.push(ThreadEvent::ToolCallUpdate(
            ToolCallUpdate::new(id)
                .status(ToolStatus::Failed)
                .content(vec![ToolCallContent::Text { text: rationale }]),
        ));
        result
    }

    pub(super) fn approval(
        &mut self,
        id: &ToolCallId,
        params: &Value,
        kind: &Kind,
    ) -> (Translation, PermissionDetails) {
        let mut result = Translation::default();
        let details = match kind {
            Kind::Command(_) => {
                let title = identity(params, "command").unwrap_or("Run command");
                if presentation::command_has_scope(params) {
                    let mut call = ToolCall::new(id.clone(), title, ToolKind::Execute);
                    if let Some(host) = identity(&params["networkApprovalContext"], "host") {
                        call.title = format!(
                            "{title} · network access to {}",
                            presentation::bounded(host)
                        );
                    }
                    call.status = ToolStatus::Completed;
                    call.content = presentation::permission_scope(params);
                    // The typed target may be only a host: the person must
                    // still be shown the command that asks for it.
                    call.raw_input = identity(params, "command")
                        .map(|command| serde_json::json!({ "command": command }).to_string());
                    if self.announced.insert(id.clone()) {
                        result.events.push(ThreadEvent::ToolCall(call));
                    } else {
                        let mut update = ToolCallUpdate::new(id.clone())
                            .status(call.status)
                            .content(call.content);
                        update.title = Some(call.title);
                        update.raw_input = call.raw_input;
                        result.events.push(ThreadEvent::ToolCallUpdate(update));
                    }
                } else {
                    self.ensure(id, title, ToolKind::Execute, &mut result);
                }
                PermissionDetails {
                    kind: ToolKind::Execute,
                    grant: command_grant(params),
                    paths: Vec::new(),
                    engine_decides: false,
                    subagent: None,
                    target: if let Some(host) = identity(&params["networkApprovalContext"], "host")
                    {
                        target::host(host)
                    } else {
                        identity(params, "command").and_then(target::command)
                    },
                }
            }
            Kind::FileChange => {
                if let Some(path) = identity(params, "grantRoot") {
                    let mut call =
                        ToolCall::new(id.clone(), "Request access to edit files", ToolKind::Edit);
                    call.locations = vec![location(path)];
                    call.content = presentation::permission_scope(params);
                    call.status = ToolStatus::Completed;
                    result.events.push(ThreadEvent::ToolCall(call));
                } else {
                    self.ensure(id, "Edit files", ToolKind::Edit, &mut result);
                }
                // A grantRoot request can cover a broader scope than the patch.
                let paths = if params["grantRoot"].is_null() {
                    self.pending_edits.get(id).cloned().unwrap_or_default()
                } else {
                    Vec::new()
                };
                PermissionDetails {
                    kind: ToolKind::Edit,
                    paths,
                    grant: None,
                    engine_decides: true,
                    subagent: None,
                    target: identity(params, "grantRoot")
                        .and_then(target::path)
                        .or_else(|| {
                            self.pending_edits
                                .contains_key(id)
                                .then(|| target::diff(id))
                                .flatten()
                        }),
                }
            }
            Kind::AdditionalPermissions => {
                self.ensure(
                    id,
                    "Request additional permissions",
                    ToolKind::Other,
                    &mut result,
                );
                let mut content = presentation::permission_scope(params);
                content.push(ToolCallContent::Text {
                    text: "Allow once continues within the current permission mode.".into(),
                });
                result.events.push(ThreadEvent::ToolCallUpdate(
                    ToolCallUpdate::new(id.clone()).content(content),
                ));
                PermissionDetails::default()
            }
            Kind::McpElicitation | Kind::McpQuestion(_) => {
                let title = identity(&params["_meta"], "tool_name").unwrap_or("MCP tool");
                self.ensure(id, title, ToolKind::Other, &mut result);
                PermissionDetails::default()
            }
        };
        (result, details)
    }

    fn track_edits(&mut self, id: &ToolCallId, changes: &Value, finished: bool) {
        self.pending_edits.remove(id);
        if !finished && let Some(paths) = diffs::approval_paths(changes) {
            self.pending_edits.insert(id.clone(), paths);
        }
    }

    fn ensure(&mut self, id: &ToolCallId, title: &str, kind: ToolKind, result: &mut Translation) {
        self.track_open(id);
        if self.announced.insert(id.clone()) {
            result.events.push(ThreadEvent::ToolCall(ToolCall::new(
                id.clone(),
                title,
                kind,
            )));
        }
    }

    fn track_open(&mut self, id: &ToolCallId) {
        if self.settled.contains(id) {
            return;
        }
        self.active.entry(id.clone()).or_insert_with(|| {
            self.next_order += 1;
            self.next_order
        });
    }

    pub(super) fn finish(&mut self) -> Translation {
        let mut active: Vec<_> = self.active.drain().collect();
        active.sort_unstable_by_key(|(_, order)| *order);
        let events = active
            .into_iter()
            .map(|(id, _)| {
                self.settled.insert(id.clone());
                ThreadEvent::ToolCallUpdate(ToolCallUpdate::new(id).status(ToolStatus::Failed))
            })
            .collect();
        Translation {
            events,
            ..Translation::default()
        }
    }
}

fn describe(id: ToolCallId, item: &Value) -> Option<ToolCall> {
    let (title, kind) = match field(item, "type") {
        "commandExecution" => (
            identity(item, "command").unwrap_or("Run command"),
            ToolKind::Execute,
        ),
        "fileChange" => ("Edit files", ToolKind::Edit),
        "webSearch" => web_action(item),
        "imageView" => ("View image", ToolKind::Read),
        "contextCompaction" => ("Compact context", ToolKind::Think),
        "imageGeneration" => ("Generate image", ToolKind::Other),
        "enteredReviewMode" | "exitedReviewMode" => ("Review changes", ToolKind::Think),
        "mcpToolCall" => (
            identity(item, "tool").unwrap_or("MCP tool"),
            ToolKind::Other,
        ),
        "dynamicToolCall" | "collabToolCall" | "collabAgentToolCall" | "collab_agent_tool_call" => {
            (
                identity(item, "tool").unwrap_or("Tool call"),
                ToolKind::Other,
            )
        }
        "functionCallOutput" => (
            identity(item, "name").unwrap_or("Tool output"),
            ToolKind::Other,
        ),
        "sleep" => ("Wait", ToolKind::Other),
        _ => return None,
    };
    let title =
        if let Some(server) = identity(item, "server").or_else(|| identity(item, "namespace")) {
            format!("{server}: {title}")
        } else {
            title.to_owned()
        };
    let mut call = ToolCall::new(id, title, kind);
    call.locations = locations(item);
    call.raw_input = if item["type"] == "fileChange" {
        diffs::raw_patch(&item["changes"])
    } else {
        present(item, "arguments").map(Value::to_string)
    };
    if !matches!(
        item["type"].as_str(),
        Some("imageGeneration" | "dynamicToolCall")
    ) {
        call.raw_output = ["result", "error", "contentItems", "output"]
            .iter()
            .find_map(|key| present(item, key))
            .map(Value::to_string);
    }
    Some(call)
}

fn web_action(item: &Value) -> (&str, ToolKind) {
    let action = &item["action"];
    match field(action, "type") {
        "openPage" | "findInPage" => (
            identity(action, "url").unwrap_or("Fetch web page"),
            ToolKind::Fetch,
        ),
        _ => (
            identity(action, "query")
                .or_else(|| identity(item, "query"))
                .unwrap_or("Search the web"),
            ToolKind::Search,
        ),
    }
}

fn locations(item: &Value) -> Vec<Location> {
    match field(item, "type") {
        "fileChange" => diffs::locations(&item["changes"]),
        "commandExecution" => item["commandActions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|action| identity(action, "path"))
            .map(location)
            .collect(),
        "imageView" => identity(item, "path").map(location).into_iter().collect(),
        "imageGeneration" => identity(item, "savedPath")
            .or_else(|| identity(item, "path"))
            .map(location)
            .into_iter()
            .collect(),
        _ => Vec::new(),
    }
}

pub(super) fn location(path: &str) -> Location {
    Location {
        path: path.into(),
        line: None,
    }
}

fn status(item: &Value, finished: bool) -> ToolStatus {
    match field(item, "status") {
        "failed" | "declined" | "interrupted" => ToolStatus::Failed,
        "completed" => ToolStatus::Completed,
        "inProgress" => ToolStatus::InProgress,
        _ if item["success"].as_bool() == Some(false) => ToolStatus::Failed,
        _ if finished => ToolStatus::Completed,
        _ => ToolStatus::InProgress,
    }
}

impl CommandOutput {
    fn content(&self, exit_code: Option<i64>) -> Vec<ToolCallContent> {
        let mut content = self.actions.clone();
        let output = self.terminal.text();
        if !output.is_empty() || exit_code.is_some() {
            content.push(ToolCallContent::Terminal {
                exit_code,
                output: output.into(),
            });
        }
        content
    }
}

fn generic_content(item: &Value) -> Vec<ToolCallContent> {
    let result = &item["result"];
    let text = [&result["content"], &item["contentItems"]]
        .into_iter()
        .filter_map(Value::as_array)
        .flatten()
        .filter_map(|entry| entry["text"].as_str())
        .chain(item["error"]["message"].as_str())
        .chain(item["output"].as_str())
        .chain(item["review"].as_str());
    text.map(|text| ToolCallContent::Text { text: text.into() })
        .collect()
}

fn present<'a>(item: &'a Value, field: &str) -> Option<&'a Value> {
    item.get(field).filter(|value| !value.is_null())
}

fn update(call: ToolCall) -> ToolCallUpdate {
    ToolCallUpdate {
        status: Some(call.status),
        title: Some(call.title),
        kind: Some(call.kind),
        content: (!call.content.is_empty()).then_some(call.content),
        locations: (!call.locations.is_empty()).then_some(call.locations),
        raw_input: call.raw_input,
        raw_output: call.raw_output,
        ..ToolCallUpdate::new(call.id)
    }
}

fn command_grant(params: &Value) -> Option<String> {
    if !(params["kind"].is_null() || params["kind"] == "command")
        || !(params["environmentId"].is_null() || params["environmentId"] == "local")
        || params["availableDecisions"] != json!(["accept", "cancel"])
        || [
            "networkApprovalContext",
            "approvalId",
            "reason",
            "additionalPermissions",
            "proposedExecpolicyAmendment",
            "proposedNetworkPolicyAmendments",
        ]
        .iter()
        .any(|key| !params[*key].is_null())
    {
        return None;
    }
    let command = identity(params, "command")?;
    let cwd = identity(params, "cwd")?;
    if command.len() > MAX_GRANT_COMMAND_BYTES
        || cwd.len() > MAX_GRANT_COMMAND_BYTES
        || !Path::new(cwd).is_absolute()
    {
        return None;
    }
    Some(json!(["codex-command", cwd, command]).to_string())
}
