//! The small subset of an unowned task notice that identifies a finished task.

use avcode_events::SubagentStatus;
use serde_json::Value;

use super::translate::string;

#[derive(Debug)]
pub(super) struct TaskCompletion {
    pub task: String,
    pub tool: Option<String>,
    pub status: SubagentStatus,
}

impl TaskCompletion {
    pub(super) fn from_frame(frame: &Value) -> Option<Self> {
        if frame["type"] != "system" || frame["task_type"] == "local_bash" {
            return None;
        }
        let status = match string(frame, "subtype")? {
            "task_notification" => string(frame, "status"),
            "task_updated" => string(&frame["patch"], "status"),
            _ => None,
        }?;
        let task = identifier(&frame["task_id"])?;
        let tool = match &frame["tool_use_id"] {
            Value::Null => None,
            value => Some(identifier(value)?.to_owned()),
        };
        Some(Self {
            task: task.to_owned(),
            tool,
            status: terminal_status(status)?,
        })
    }
}

pub(super) fn terminal_status(status: &str) -> Option<SubagentStatus> {
    match status {
        "completed" => Some(SubagentStatus::Completed),
        "failed" => Some(SubagentStatus::Failed),
        "stopped" | "killed" => Some(SubagentStatus::Cancelled),
        _ => None,
    }
}

fn identifier(value: &Value) -> Option<&str> {
    value
        .as_str()
        .filter(|id| !id.is_empty() && id.len() <= 256)
}
