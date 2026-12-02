//! Recognizes the assistant messages a Claude refusal retry replaces.

use std::collections::HashMap;

use avcode_events::ToolCallId;
use serde_json::Value;

use super::{Translation, blocks, string, tools::ToolCalls};

#[derive(Debug, Default)]
pub(super) struct Messages(HashMap<String, Message>);

#[derive(Debug, Default)]
struct Message {
    item: Option<String>,
    tools: Vec<ToolCallId>,
}

impl Messages {
    pub(super) fn remember(&mut self, frame: &Value) {
        if frame["type"] != "assistant" {
            return;
        }
        let Some(uuid) = string(frame, "uuid").filter(|id| !id.is_empty()) else {
            return;
        };
        let message = &frame["message"];
        let entry = self.0.entry(uuid.to_owned()).or_default();
        entry.item = string(message, "id").map(str::to_owned);
        entry.tools.extend(
            blocks(message)
                .filter(|block| block["type"] == "tool_use")
                .filter_map(|block| string(block, "id").map(ToolCallId::new)),
        );
    }

    pub(super) fn apply(
        &mut self,
        frame: &Value,
        tools: &mut ToolCalls,
        out: &mut Translation,
    ) -> Vec<String> {
        let mut items = Vec::new();
        for uuid in frame["retracted_message_uuids"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if let Some(message) = self.0.remove(uuid) {
                out.events
                    .extend(message.tools.iter().filter_map(|tool| tools.retract(tool)));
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
