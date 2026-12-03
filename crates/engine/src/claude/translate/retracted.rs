//! Matches replacement envelopes to the answer items and tool calls they withdraw.

use std::collections::{HashMap, HashSet};

use avcode_events::ToolCallId;
use serde_json::Value;

use super::{Translation, blocks, string, tools::ToolCalls};

#[derive(Debug, Default)]
pub(super) struct Messages {
    envelopes: HashMap<String, Message>,
    withdrawn: HashSet<String>,
}

#[derive(Debug, Default)]
struct Message {
    item: Option<String>,
    tools: Vec<ToolCallId>,
}

impl Messages {
    pub(super) fn was_withdrawn(&self, frame: &Value) -> bool {
        string(frame, "uuid").is_some_and(|id| self.withdrawn.contains(id))
    }

    pub(super) fn remember(&mut self, frame: &Value) {
        if frame["type"] != "assistant" {
            return;
        }
        let Some(uuid) =
            string(frame, "uuid").filter(|id| crate::thread_log::bounded_harness_id(id))
        else {
            return;
        };
        let message = &frame["message"];
        let entry = self.envelopes.entry(uuid.to_owned()).or_default();
        entry.item = string(message, "id").map(str::to_owned);
        entry.tools.extend(tool_ids(message).map(ToolCallId::new));
    }

    pub(super) fn apply(
        &mut self,
        frame: &Value,
        tools: &mut ToolCalls,
        out: &mut Translation,
    ) -> Vec<String> {
        let mut items = Vec::new();
        let (field, reused) = if frame["type"] == "assistant" {
            (
                "supersedes",
                tool_ids(&frame["message"]).collect::<HashSet<_>>(),
            )
        } else {
            ("retracted_message_uuids", HashSet::new())
        };
        for uuid in frame[field]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|uuid| Some(*uuid) != string(frame, "uuid"))
        {
            if let Some(message) = self.envelopes.remove(uuid) {
                self.withdrawn.insert(uuid.to_owned());
                out.events.extend(
                    message
                        .tools
                        .iter()
                        .filter(|tool| !reused.contains(tool.0.as_str()))
                        .filter_map(|tool| tools.retract(tool)),
                );
                if let Some(id) = message.item
                    && !items.contains(&id)
                {
                    items.push(id);
                }
            }
        }
        items
    }
}

fn tool_ids(message: &Value) -> impl Iterator<Item = &str> {
    blocks(message)
        .filter(|block| {
            matches!(
                string(block, "type"),
                Some("tool_use" | "server_tool_use" | "mcp_tool_use")
            )
        })
        .filter_map(|block| string(block, "id"))
}
