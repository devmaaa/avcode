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
use super::{Translation, field, presentation};

mod commands;
mod plan_output;

use commands::CommandOutput;
use plan_output::PlanOutput;

const MAX_GRANT_COMMAND_BYTES: usize = 4096;

#[derive(Default)]
pub(super) struct Tools {
    announced: HashSet<ToolCallId>,
    started: HashSet<ToolCallId>,
    settled: HashSet<ToolCallId>,
    active: HashMap<ToolCallId, usize>,
    next_order: usize,
    commands: HashMap<ToolCallId, CommandOutput>,
    pending_edits: HashMap<ToolCallId, Vec<String>>,
    plans: HashMap<ToolCallId, PlanOutput>,
    denied: HashMap<ToolCallId, String>,
    mcp: HashSet<ToolCallId>,
}

impl Tools {
    pub(super) fn item(&mut self, id: ToolCallId, item: &Value, finished: bool) -> Translation {
        if !finished && (!self.started.insert(id.clone()) || self.settled.contains(&id)) {
            self.restart(&id);
        }
        let Some(mut call) = describe(id.clone(), item) else {
            return Translation::notice("ignored an unrecognized thread item type");
        };
        call.status = status(item, finished);
        if field(item, "type") == "fileChange" {
            self.track_edits(&id, &item["changes"], finished);
        }
        call.content = match field(item, "type") {
            "commandExecution" => self.command(&id, item, call.status.is_finished()),
            "fileChange" => diffs::changes(&item["changes"]).0,
            "webSearch" => presentation::search_results(&item["results"]),
            "imageGeneration" => presentation::image_result(item),
            "dynamicToolCall" => presentation::dynamic_result(&item["contentItems"]),
            _ => generic_content(item),
        };
        if let Some(reason) = self.denied.get(&id) {
            call.status = ToolStatus::Declined;
            call.content.push(ToolCallContent::Text {
                text: reason.clone(),
            });
        }
        if let Some(exit_code) = item["exitCode"].as_i64() {
            call.raw_output = Some(json!({ "exitCode": exit_code }).to_string());
        }
        if field(item, "type") == "mcpToolCall" {
            if call.status.is_finished() {
                self.mcp.remove(&id);
            } else {
                self.mcp.insert(id.clone());
            }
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

    pub(super) fn keep_commands(mut self, ids: &[ToolCallId]) -> Self {
        self.commands.retain(|id, _| ids.contains(id));
        self.announced.retain(|id| ids.contains(id));
        Self {
            commands: self.commands,
            announced: self.announced,
            ..Self::default()
        }
    }

    pub(super) fn retained_command(&self, id: &ToolCallId) -> Option<Vec<ToolCallContent>> {
        self.commands.get(id).and_then(CommandOutput::retained)
    }

    pub(super) fn command_snapshot(&mut self, id: ToolCallId, item: &Value) -> Translation {
        if self.announced.contains(&id) {
            Translation::default()
        } else {
            self.item(id, item, false)
        }
    }

    fn restart(&mut self, id: &ToolCallId) {
        self.announced.remove(id);
        self.settled.remove(id);
        self.active.remove(id);
        self.commands.remove(id);
        self.pending_edits.remove(id);
        self.plans.remove(id);
        self.denied.remove(id);
        self.mcp.remove(id);
    }

    pub(super) fn mcp_progress(&self, id: ToolCallId, message: &str) -> Translation {
        if !self.mcp.contains(&id) || message.is_empty() {
            return Translation::default();
        }
        let mut update = ToolCallUpdate::new(id);
        update.progress = Some(presentation::bounded(message));
        Translation::with(ThreadEvent::ToolCallUpdate(update))
    }

    pub(super) fn patch(&mut self, id: ToolCallId, changes: &Value) -> Translation {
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
        if finished {
            let mut update = ToolCallUpdate::new(id.clone()).status(ToolStatus::Completed);
            update.content = if text.is_empty() {
                self.plans.remove(&id).and_then(|plan| plan.retained())
            } else {
                self.plans.remove(&id);
                Some(vec![ToolCallContent::Text { text: text.into() }])
            };
            result.events.push(ThreadEvent::ToolCallUpdate(update));
            self.active.remove(&id);
            self.settled.insert(id);
        } else {
            result.tool_progress = !text.is_empty();
            self.plans
                .entry(id.clone())
                .or_default()
                .save(id, text, &mut result.events);
        }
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
                .status(ToolStatus::Declined)
                .content(vec![ToolCallContent::Text { text: rationale }]),
        ));
        result
    }

    pub(super) fn approval(
        &mut self,
        id: &ToolCallId,
        params: &Value,
        kind: &Kind,
    ) -> Option<(Translation, PermissionDetails)> {
        let mut result = Translation::default();
        let details = match kind {
            Kind::Command(_) => self.command_approval(id, params, &mut result),
            Kind::FileChange => self.file_approval(id, params)?,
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
                let mut update = ToolCallUpdate::new(id.clone()).content(content);
                update.raw_input = presentation::approval_input(params);
                result.events.push(ThreadEvent::ToolCallUpdate(update));
                PermissionDetails::default()
            }
            Kind::McpElicitation | Kind::McpQuestion(_) => {
                let title = identity(&params["_meta"], "tool_name").unwrap_or("MCP tool");
                self.ensure(id, title, ToolKind::Other, &mut result);
                PermissionDetails::default()
            }
        };
        Some((result, details))
    }

    fn file_approval(&self, id: &ToolCallId, params: &Value) -> Option<PermissionDetails> {
        let paths = self.pending_edits.get(id)?;
        // The permission still names the exact patch. The target carries an
        // additional folder grant, if any, independently of later patch updates.
        let (paths, target) = if params["grantRoot"].is_null() {
            (paths.clone(), target::diff(id))
        } else {
            let target = target::path(params["grantRoot"].as_str()?)?;
            (Vec::new(), Some(target))
        };
        Some(PermissionDetails {
            kind: ToolKind::Edit,
            paths,
            engine_decides: true,
            target,
            ..PermissionDetails::default()
        })
    }

    fn command_approval(
        &mut self,
        id: &ToolCallId,
        params: &Value,
        result: &mut Translation,
    ) -> PermissionDetails {
        if self.settled.contains(id) {
            self.restart(id);
            self.started.remove(id);
        }
        let command = params["command"].as_str();
        let host = params["networkApprovalContext"]["host"].as_str();
        let network_only = presentation::managed_network_host(params);
        let title = command.map_or_else(
            || {
                network_only.map_or_else(
                    || "Run command".into(),
                    |host| format!("Network access to {host}"),
                )
            },
            presentation::bounded,
        );
        let mut call = ToolCall::new(id.clone(), title, ToolKind::Execute);
        call.raw_input = presentation::approval_input(params);
        let scoped = presentation::command_has_scope(params);
        if scoped {
            if let Some(host) = host.filter(|_| network_only.is_none()) {
                call.title = format!(
                    "{} · network access to {}",
                    call.title,
                    presentation::bounded(host)
                );
            }
            call.status = ToolStatus::Completed;
            call.content = presentation::permission_scope(params);
        } else {
            self.track_open(id);
        }
        if self.announced.insert(id.clone()) {
            result.events.push(ThreadEvent::ToolCall(call));
        } else {
            let mut update = update(call);
            if !scoped {
                update.status = None;
            }
            result.events.push(ThreadEvent::ToolCallUpdate(update));
        }
        PermissionDetails {
            kind: ToolKind::Execute,
            grant: command_grant(params),
            target: if let Some(host) = host {
                target::host(host)
            } else {
                command.and_then(target::command)
            },
            ..PermissionDetails::default()
        }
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

    pub(super) fn finish(&mut self, status: ToolStatus) -> Translation {
        let mut active: Vec<_> = self.active.drain().collect();
        active.sort_unstable_by_key(|(_, order)| *order);
        let events = active
            .into_iter()
            .map(|(id, _)| {
                self.settled.insert(id.clone());
                let content = self
                    .commands
                    .remove(&id)
                    .and_then(|output| output.retained())
                    .or_else(|| self.plans.remove(&id).and_then(|plan| plan.retained()));
                let mut update = ToolCallUpdate::new(id).status(status);
                update.content = content;
                ThreadEvent::ToolCallUpdate(update)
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
            item["command"].as_str().unwrap_or("Run command"),
            ToolKind::Execute,
        ),
        "fileChange" => ("Edit files", ToolKind::Edit),
        "webSearch" => web_action(item),
        "imageView" => ("View image", ToolKind::Read),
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
    let title = if kind == ToolKind::Execute {
        presentation::bounded(title)
    } else if let Some(server) = identity(item, "server").or_else(|| identity(item, "namespace")) {
        format!("{server}: {title}")
    } else {
        title.to_owned()
    };
    let mut call = ToolCall::new(id, title, kind);
    call.locations = locations(item);
    call.raw_input = match field(item, "type") {
        "fileChange" => diffs::raw_patch(&item["changes"]),
        "commandExecution" => presentation::approval_input(item)
            .or_else(|| present(item, "arguments").map(Value::to_string)),
        _ => present(item, "arguments").map(Value::to_string),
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
        "failed" => ToolStatus::Failed,
        "declined" => ToolStatus::Declined,
        "interrupted" => ToolStatus::Stopped,
        "completed" => ToolStatus::Completed,
        "inProgress" => ToolStatus::InProgress,
        _ if item["success"].as_bool() == Some(false) => ToolStatus::Failed,
        _ if finished => ToolStatus::Completed,
        _ => ToolStatus::InProgress,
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
    let command = params["command"].as_str()?;
    let cwd = params["cwd"].as_str()?;
    if command.len() > MAX_GRANT_COMMAND_BYTES
        || cwd.len() > MAX_GRANT_COMMAND_BYTES
        || !Path::new(cwd).is_absolute()
    {
        return None;
    }
    Some(json!(["codex-command", cwd, command]).to_string())
}
