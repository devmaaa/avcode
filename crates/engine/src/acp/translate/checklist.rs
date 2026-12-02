//! Translates Antigravity's native checklist snapshots to the thread plan.

use avcode_events::{PlanEntry, PlanEntryPriority, PlanEntryStatus, ThreadEvent};
use serde_json::Value;

use super::{Shape, Translator};

impl Translator {
    /// The outer option marks checklist calls, whose status-only patches have no plan.
    pub(super) fn checklist(
        &mut self,
        shape: &mut Shape,
        tool: &Value,
    ) -> Option<Option<ThreadEvent>> {
        let id = tool["toolCallId"]
            .as_str()
            .filter(|id| crate::thread_log::bounded_harness_id(id))?;
        if tool["title"] == "Run update_steps"
            && (tool["kind"].is_null() || tool["kind"] == "other")
            && tool["_meta"]["is_mcp_tool_call"] != true
        {
            self.checklists.insert(id.to_owned());
        }
        if !self.checklists.contains(id) {
            return None;
        }
        if matches!(tool["status"].as_str(), Some("completed" | "failed")) {
            self.checklists.remove(id);
        }
        Some(
            shape
                .list(&tool["rawInput"]["steps"], step)
                .map(|entries| ThreadEvent::Plan { entries }),
        )
    }
}

fn step(shape: &mut Shape, value: &Value) -> Option<PlanEntry> {
    shape.fields(value, &["title", "status"]);
    let content = value["title"].as_str()?.to_owned();
    let status = match value["status"].as_str() {
        Some("in_progress") => PlanEntryStatus::InProgress,
        Some("done" | "completed") => PlanEntryStatus::Completed,
        Some("pending") | None => PlanEntryStatus::Pending,
        _ => {
            shape.drift = true;
            PlanEntryStatus::Unknown
        }
    };
    Some(PlanEntry {
        content,
        priority: PlanEntryPriority::Medium,
        status,
    })
}
