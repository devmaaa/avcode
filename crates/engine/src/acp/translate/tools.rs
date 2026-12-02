//! ACP tool fields and the tool metadata used when a permission is requested.

use avcode_events::{
    Diff, DiffOperation, Location, ThreadEvent, ToolCall, ToolCallContent, ToolCallId,
    ToolCallUpdate, ToolKind, ToolStatus,
};
use serde_json::Value;

use crate::driver::PermissionDetails;

use super::{Shape, Translator, block_text, command};

const MAX_TOOLS: usize = 128;

#[derive(Debug, Default)]
pub(super) struct ToolState {
    pub(super) permission: PermissionDetails,
    status: Option<ToolStatus>,
    announced: bool,
    command: command::Output,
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
        &self,
        status: Option<ToolStatus>,
    ) -> Vec<ThreadEvent> {
        self.running_tools()
            .into_iter()
            .filter_map(|id| {
                let content = self.tools.get(&id)?.command.retained();
                if status.is_none() && content.is_none() {
                    return None;
                }
                let mut update = ToolCallUpdate::new(id);
                update.status = status;
                update.content = content;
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
        Some(ThreadEvent::ToolCallUpdate(
            ToolCallUpdate::new(id).status(ToolStatus::Declined),
        ))
    }

    pub(super) fn tool_update(&mut self, shape: &mut Shape, value: &Value) -> Option<ThreadEvent> {
        let update = fields(shape, value)?;
        let start = value["sessionUpdate"] == "tool_call";
        let current = self.tools.get(&update.id).and_then(|tool| tool.status);
        let event = self.record(update, value, start);
        if let ThreadEvent::ToolCallUpdate(update) = &event
            && command::output_only(value)
            && update.status.or(current) == current
            && update.content.is_none()
            && update.terminal_patch.is_none()
            && update.progress.is_none()
            && update.raw_output.is_none()
        {
            return None;
        }
        Some(event)
    }

    pub(in crate::acp) fn permission_tool(
        &mut self,
        shape: &mut Shape,
        value: &Value,
    ) -> Option<(ThreadEvent, ToolCallId, PermissionDetails)> {
        let update = fields(shape, value)?;
        let id = update.id.clone();
        let finished = self
            .tools
            .get(&id)
            .is_some_and(|tool| tool.status.is_some_and(ToolStatus::is_finished));
        if finished {
            self.tools.remove(&id);
        }
        let event = self.record(update, value, value["sessionUpdate"] == "tool_call");
        let mut details = self.tools.get(&id)?.permission.clone();
        details.target = permission_target(value, details.kind);
        Some((event, id, details))
    }

    fn record(&mut self, mut update: ToolCallUpdate, value: &Value, start: bool) -> ThreadEvent {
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
        state.status = update.status.or(state.status);
        if new {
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
            })
        } else {
            ThreadEvent::ToolCallUpdate(update)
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
    shape.fields(
        value,
        &[
            "sessionUpdate",
            "toolCallId",
            "title",
            "name",
            "kind",
            "status",
            "content",
            "locations",
            "rawInput",
            "rawOutput",
        ],
    );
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
    shape.fields(location, &["path", "line"]);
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
            shape.fields(value, &["type", "content"]);
            block_text(shape, &value["content"])
                .map(|text| ToolCallContent::Text { text })
                .or(Some(ToolCallContent::Unknown))
        }
        "diff" => {
            shape.fields(value, &["type", "path", "oldText", "newText"]);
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
            shape.fields(value, &["type", "terminalId", "output"]);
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
