//! ACP tool fields and the tool metadata used when a permission is requested.

use avcode_events::{
    Diff, DiffOperation, Location, ThreadEvent, ToolCall, ToolCallContent, ToolCallId,
    ToolCallUpdate, ToolKind, ToolStatus,
};
use serde_json::Value;

use crate::driver::PermissionDetails;
use crate::driver::tool_output::EditProgress;

use super::{Shape, Translator, Update, block_text, command, permission_contract};

const MAX_TOOLS: usize = 128;

#[derive(Debug, Default)]
pub(super) struct ToolState {
    pub(super) permission: PermissionDetails,
    evidence: permission_contract::Evidence,
    status: Option<ToolStatus>,
    announced: bool,
    command: command::Output,
    edit: EditProgress,
    structured_edit: bool,
}

impl ToolState {
    fn retain_edit(&mut self, update: &mut ToolCallUpdate, intermediate: bool, initial: bool) {
        self.structured_edit |= self.permission.kind == ToolKind::Edit
            || update
                .content
                .iter()
                .flatten()
                .any(|item| matches!(item, ToolCallContent::Diff(_)));
        if !intermediate || update.status.is_some_and(ToolStatus::is_finished) {
            if let Some(pending) = self.edit.take() {
                update.content = update.content.take().or(pending.content);
                update.raw_input = update.raw_input.take().or(pending.raw_input);
                update.raw_output = update.raw_output.take().or(pending.raw_output);
                update.locations = update.locations.take().or(pending.locations);
                update.title = update.title.take().or(pending.title);
                update.kind = update.kind.or(pending.kind);
            }
            return;
        }
        if !self.structured_edit {
            return;
        }
        let mut evidence = ToolCallUpdate::new(update.id.clone());
        evidence.content = update.content.take();
        evidence.raw_input = update.raw_input.take();
        evidence.raw_output = update.raw_output.take();
        evidence.locations = update.locations.take();
        if !initial {
            evidence.title = update.title.take();
            evidence.kind = update.kind.take();
        }
        if evidence == ToolCallUpdate::new(evidence.id.clone()) {
            return;
        }
        let evidence = self.edit.update(evidence);
        if evidence.retention.is_some() && update.status == self.status {
            update.status = None;
        }
        update.content = evidence.content;
        update.raw_input = evidence.raw_input;
        update.raw_output = evidence.raw_output;
        update.locations = evidence.locations;
        update.title = evidence.title.or(update.title.take());
        update.kind = evidence.kind.or(update.kind);
        update.payload.edit_versions_omitted = evidence.payload.edit_versions_omitted;
        update.retention = evidence.retention;
    }
}

impl Translator {
    pub(in crate::acp) fn running_tools(&self) -> Vec<ToolCallId> {
        self.tools
            .iter()
            .filter(|(_, tool)| {
                matches!(
                    tool.status,
                    Some(ToolStatus::InProgress | ToolStatus::Background)
                )
            })
            .map(|(id, _)| id.clone())
            .collect()
    }

    pub(in crate::acp) fn mark_background(&mut self) -> Vec<ThreadEvent> {
        let mut events = Vec::new();
        for (id, state) in &mut self.tools {
            if state.status == Some(ToolStatus::InProgress) {
                state.status = Some(ToolStatus::Background);
                events.push(ThreadEvent::ToolCallUpdate(
                    ToolCallUpdate::new(id.clone()).status(ToolStatus::Background),
                ));
            }
        }
        events
    }

    pub(in crate::acp) fn settle_tool_output(
        &mut self,
        status: Option<ToolStatus>,
    ) -> Vec<ThreadEvent> {
        self.tools
            .iter_mut()
            .filter(|(_, state)| state.status.is_none_or(|status| !status.is_finished()))
            .filter_map(|(id, state)| {
                let content = state.command.retained();
                let pending = state.edit.take();
                if status.is_none() && content.is_none() && pending.is_none() {
                    return None;
                }
                let mut update = pending.unwrap_or_else(|| ToolCallUpdate::new(id.clone()));
                update.status = status;
                update.content = update.content.or(content);
                state.status = status.or(state.status);
                Some(ThreadEvent::ToolCallUpdate(update))
            })
            .collect()
    }

    fn remember_tool(&mut self, id: &ToolCallId) {
        if self.tools.contains_key(id) || self.tools.len() < MAX_TOOLS {
            return;
        }
        let victim = self
            .tools
            .iter()
            .find(|(_, tool)| tool.status.is_some_and(ToolStatus::is_finished))
            .or_else(|| self.tools.iter().next())
            .map(|(id, _)| id.clone());
        if let Some(victim) = victim {
            self.tools.remove(&victim);
        }
    }

    pub(in crate::acp) fn decline_tool(&mut self, id: ToolCallId) -> Option<ThreadEvent> {
        let tool = self.tools.get_mut(&id)?;
        if tool.status.is_some_and(ToolStatus::is_finished) {
            return None;
        }
        tool.status = Some(ToolStatus::Declined);
        let mut update = tool.edit.take().unwrap_or_else(|| ToolCallUpdate::new(id));
        update.status = Some(ToolStatus::Declined);
        update.content = update.content.or_else(|| tool.command.retained());
        Some(ThreadEvent::ToolCallUpdate(update))
    }

    pub(super) fn tool_update(&mut self, shape: &mut Shape, value: &Value) -> Option<Update> {
        let update = fields(shape, value)?;
        let start = value["sessionUpdate"] == "tool_call";
        let current = self.tools.get(&update.id).and_then(|tool| tool.status);
        let (event, deferred) = self.record(update, value, start, false);
        if let Some(deferred) = deferred {
            return Some(Update::Addressed {
                item: event,
                chunk: ThreadEvent::ToolCallUpdate(deferred),
            });
        }
        let mut event = event;
        if let ThreadEvent::ToolCallUpdate(update) = &mut event
            && command::output_only(value)
            && update.status.or(current) == current
            && update.content.is_none()
            && update.terminal_patch.is_none()
            && update.progress.is_none()
            && update.raw_output.is_none()
        {
            update.retention.as_ref()?;
            update.status = None;
        }
        Some(Update::Event(event))
    }

    pub(in crate::acp) fn permission_tool(
        &mut self,
        shape: &mut Shape,
        value: &Value,
    ) -> Option<(ThreadEvent, ToolCallId, PermissionDetails)> {
        let mut update = fields(shape, value)?;
        if value.get("rawInput").is_some_and(Value::is_null) {
            update.title = update.title.or_else(|| Some("ACP tool call".into()));
            update.raw_input = update.raw_input.or_else(|| Some("null".into()));
        }
        let id = update.id.clone();
        let finished = self
            .tools
            .get(&id)
            .is_some_and(|tool| tool.status.is_some_and(ToolStatus::is_finished));
        if finished {
            self.tools.remove(&id);
        }
        let (event, _) = self.record(update, value, value["sessionUpdate"] == "tool_call", true);
        let state = self.tools.get(&id)?;
        let mut details = state.permission.clone();
        details.target = permission_target(value, details.kind);
        let folder = self.working_folder.as_deref();
        let description = state.evidence.describe(folder);
        shape.drift |= description.is_err();
        details = details.describe(state.evidence.name(), description);
        if state.evidence.name().is_empty() {
            details = details.review_note("The agent gave no tool name.");
        }
        if let Some((folder, inherited)) = state.evidence.session_folder(folder) {
            let folder = Value::String(folder.to_owned());
            let note = if inherited {
                format!("Working folder inherited from this session:\n{folder}")
            } else {
                format!(
                    "The agent did not state a working folder in a form avcode knows. The session’s folder is:\n{folder}"
                )
            };
            details = details.review_note(&note);
        }
        details = details
            .review_extras(&state.evidence.extras())
            .review_extras(&value[super::super::permission::REQUEST_EXTRAS]);
        Some((event, id, details))
    }

    fn record(
        &mut self,
        mut update: ToolCallUpdate,
        value: &Value,
        start: bool,
        permission: bool,
    ) -> (ThreadEvent, Option<ToolCallUpdate>) {
        let repeated = start
            && self
                .tools
                .get(&update.id)
                .is_some_and(|tool| tool.announced);
        if repeated {
            self.tools.remove(&update.id);
        }
        let new = !self.tools.contains_key(&update.id);
        self.remember_tool(&update.id);
        let state = self.tools.entry(update.id.clone()).or_default();
        let late_start = start && state.status.is_some_and(ToolStatus::is_finished);
        state.announced |= start;
        state.evidence.update(value, update.kind);
        let details = &mut state.permission;
        if let Some(kind) = update.kind {
            details.kind = kind;
        }
        if let Some(locations) = &update.locations
            && value["locations"]
                .as_array()
                .is_some_and(|items| items.len() == locations.len())
        {
            details.paths = locations
                .iter()
                .take(32)
                .filter(|location| location.path.len() <= 4096)
                .map(|location| location.path.clone())
                .collect();
        } else if !value["locations"].is_null() || update.raw_input.is_some() {
            // Partial locations or new input without locations cannot establish scope.
            details.paths.clear();
        }
        if late_start && !update.status.is_some_and(ToolStatus::is_finished) {
            update.status = None;
        }
        if state.status == Some(ToolStatus::Declined)
            && update.status != Some(ToolStatus::Completed)
        {
            update.status = None;
        }
        command::enrich(
            &mut update,
            value,
            details.kind,
            (!late_start).then_some(&mut state.command),
            new,
        );
        let open = state.status.is_none_or(|status| !status.is_finished());
        if open {
            state.retain_edit(&mut update, !permission, new);
        } else {
            update.retention = None;
        }
        state.status = update.status.or(state.status);
        if new {
            let deferred = update.retention.take().map(|retention| {
                let mut carrier = ToolCallUpdate::new(update.id.clone());
                carrier.retention = Some(retention);
                carrier
            });
            (
                ThreadEvent::ToolCall(ToolCall {
                    id: update.id,
                    title: update.title.unwrap_or_else(|| "Tool call".into()),
                    kind: update.kind.unwrap_or_default(),
                    status: update.status.unwrap_or_default(),
                    progress: update.progress,
                    content: update.content.unwrap_or_default(),
                    locations: update.locations.unwrap_or_default(),
                    raw_input: update.raw_input,
                    raw_output: update.raw_output,
                    payload: update.payload,
                }),
                deferred,
            )
        } else {
            (ThreadEvent::ToolCallUpdate(update), None)
        }
    }
}

fn permission_target(value: &Value, kind: ToolKind) -> Option<avcode_events::PermissionTarget> {
    use crate::permission_target as target;
    if kind == ToolKind::Execute {
        return target::command(command::command_line(&value["rawInput"])?);
    }
    let [location] = value["locations"].as_array()?.as_slice() else {
        return None;
    };
    target::path(location["path"].as_str()?)
}

fn fields(shape: &mut Shape, value: &Value) -> Option<ToolCallUpdate> {
    shape.fields(value, permission_contract::TOOL_FIELDS);
    let id = shape.parsed(
        value["toolCallId"]
            .as_str()
            .filter(|id| crate::thread_log::bounded_harness_id(id)),
    )?;
    let kind = (!value["kind"].is_null()).then(|| tool_kind(shape, &value["kind"]));
    let locations = shape.list(&value["locations"], location);
    let mut content = content_parts(shape, &value["content"]);
    if !value["locations"].is_null()
        && value["locations"].as_array().map(Vec::len) != locations.as_ref().map(Vec::len)
    {
        content
            .get_or_insert_with(Vec::new)
            .push(ToolCallContent::Unknown);
    }
    let status = value["status"]
        .as_str()
        .filter(|status| {
            matches!(
                *status,
                "pending" | "in_progress" | "completed" | "failed" | "stopped" | "declined"
            )
        })
        .and_then(|_| serde_json::from_value(value["status"].clone()).ok());
    shape.drift |= !value["status"].is_null() && status.is_none();
    Some(ToolCallUpdate {
        id: super::compaction::tool_id(id),
        title: shape.optional_text(&value["title"]),
        kind,
        status,
        progress: None,
        content,
        locations,
        terminal_patch: None,
        raw_input: value
            .get("rawInput")
            .filter(|value| !value.is_null())
            .map(Value::to_string),
        raw_output: value
            .get("rawOutput")
            .filter(|value| !value.is_null())
            .map(Value::to_string),
        payload: Default::default(),
        retention: None,
    })
}

fn content_parts(shape: &mut Shape, value: &Value) -> Option<Vec<ToolCallContent>> {
    shape
        .list(value, |shape, part| {
            let decoded = contents(shape, part);
            Some(shape.parsed(decoded).unwrap_or(ToolCallContent::Unknown))
        })
        .or_else(|| (!value.is_null()).then(|| vec![ToolCallContent::Unknown]))
}

fn tool_kind(shape: &mut Shape, value: &Value) -> ToolKind {
    shape.drift |= !matches!(
        value.as_str(),
        Some(
            "read"
                | "edit"
                | "delete"
                | "move"
                | "search"
                | "execute"
                | "think"
                | "fetch"
                | "switch_mode"
                | "other"
        )
    );
    serde_json::from_value(value.clone()).unwrap_or(ToolKind::Other)
}

fn location(shape: &mut Shape, location: &Value) -> Option<Location> {
    shape.fields(location, &["path", "line", "_meta"]);
    Some(Location {
        path: location["path"].as_str()?.to_owned(),
        line: location["line"]
            .as_u64()
            .and_then(|line| u32::try_from(line).ok()),
    })
}

fn contents(shape: &mut Shape, value: &Value) -> Option<ToolCallContent> {
    match value["type"].as_str()? {
        "content" => {
            shape.fields(value, &["type", "content", "_meta"]);
            block_text(shape, &value["content"])
                .map(|text| ToolCallContent::Text { text })
                .or(Some(ToolCallContent::Unknown))
        }
        "diff" => {
            shape.fields(value, &["type", "path", "oldText", "newText", "_meta"]);
            let old_text = shape.optional_text(&value["oldText"]);
            let operation = match &value["oldText"] {
                Value::Null => DiffOperation::Created,
                Value::String(_) => DiffOperation::Replacement,
                _ => DiffOperation::Unknown,
            };
            Some(ToolCallContent::Diff(Diff {
                operation: Some(operation),
                unified_patch: None,
                path: value["path"].as_str()?.to_owned(),
                old_text,
                new_text: value["newText"].as_str()?.to_owned(),
            }))
        }
        "terminal" => {
            // ACP embeds a terminal by id. Some harnesses also give inline output.
            shape.fields(value, &["type", "terminalId", "output", "_meta"]);
            if let Some(output) = shape.optional_text(&value["output"]) {
                Some(ToolCallContent::Terminal {
                    exit_code: None,
                    output,
                })
            } else {
                shape.parsed(value["terminalId"].as_str().filter(|id| !id.is_empty()))?;
                Some(ToolCallContent::Text {
                    text: command::UNAVAILABLE.into(),
                })
            }
        }
        "session" => Some(ToolCallContent::Unknown),
        _ => None,
    }
}
