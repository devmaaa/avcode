//! ACP tool fields and the tool metadata used when a permission is requested.

use avcode_events::{
    Diff, DiffOperation, Location, ThreadEvent, ToolCall, ToolCallContent, ToolCallId,
    ToolCallUpdate, ToolKind, ToolStatus,
};
use serde_json::Value;

use crate::driver::PermissionDetails;

use super::{Shape, Translator, block_text, command};

#[derive(Debug, Default)]
pub(super) struct ToolState {
    pub(super) permission: PermissionDetails,
    status: Option<ToolStatus>,
    command: command::Output,
}

impl Translator {
    pub(super) fn tool_update(&mut self, shape: &mut Shape, value: &Value) -> Option<ThreadEvent> {
        let update = fields(shape, value)?;
        let start = value["sessionUpdate"] == "tool_call";
        Some(self.record(update, value, start))
    }

    pub(in crate::acp) fn permission_tool(
        &mut self,
        shape: &mut Shape,
        value: &Value,
    ) -> Option<(ThreadEvent, ToolCallId, PermissionDetails)> {
        let update = fields(shape, value)?;
        let id = update.id.clone();
        let event = self.record(update, value, true);
        let mut details = self.tools.get(&id)?.permission.clone();
        details.target = permission_target(value, details.kind);
        Some((event, id, details))
    }

    fn record(&mut self, mut update: ToolCallUpdate, value: &Value, start: bool) -> ThreadEvent {
        let new = !self.tools.contains_key(&update.id);
        let state = self.tools.entry(update.id.clone()).or_default();
        let details = &mut state.permission;
        let late_start = start && state.status.is_some_and(ToolStatus::is_finished);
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
                .map(|location| location.path.clone())
                .collect();
        } else if !value["locations"].is_null() || update.raw_input.is_some() {
            // Partial locations or new input without locations cannot establish scope.
            details.paths.clear();
        }
        if late_start {
            update.status = None;
            update.content = None;
            update.raw_output = None;
        }
        command::enrich(
            &mut update,
            value,
            details.kind,
            (!late_start).then_some(&mut state.command),
        );
        state.status = update.status.or(state.status);
        if new {
            ThreadEvent::ToolCall(ToolCall {
                id: update.id,
                title: update.title.unwrap_or_else(|| "Tool call".into()),
                kind: update.kind.unwrap_or_default(),
                status: update.status.unwrap_or_default(),
                content: update.content.unwrap_or_default(),
                locations: update.locations.unwrap_or_default(),
                raw_input: update.raw_input,
                raw_output: update.raw_output,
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
    let id = shape.parsed(value["toolCallId"].as_str().filter(|id| !id.is_empty()))?;
    let kind = (!value["kind"].is_null()).then(|| tool_kind(shape, &value["kind"]));
    let status = value["status"]
        .as_str()
        .filter(|status| matches!(*status, "pending" | "in_progress" | "completed" | "failed"))
        .and_then(|_| serde_json::from_value(value["status"].clone()).ok());
    shape.drift |= !value["status"].is_null() && status.is_none();
    Some(ToolCallUpdate {
        id: ToolCallId::new(id),
        title: shape.optional_text(&value["title"]),
        kind,
        status,
        content: shape.list(&value["content"], contents),
        locations: shape.list(&value["locations"], location),
        raw_input: value
            .get("rawInput")
            .filter(|value| !value.is_null())
            .map(Value::to_string),
        raw_output: value
            .get("rawOutput")
            .filter(|value| !value.is_null())
            .map(Value::to_string),
    })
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
                Value::String(_) => DiffOperation::Modified,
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
