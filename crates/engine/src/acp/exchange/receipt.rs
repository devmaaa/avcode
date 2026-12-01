//! ACP v1 activity has a session id but no prompt id.

use serde_json::Value;

use super::Exchange;

pub(super) fn belongs_to_prompt(update: &Value) -> bool {
    matches!(
        update["sessionUpdate"].as_str(),
        Some(
            "user_message_chunk"
                | "agent_message_chunk"
                | "agent_thought_chunk"
                | "tool_call"
                | "tool_call_update"
                | "plan"
                | "usage_update"
                | "compaction_update"
                | "compaction_summary_chunk"
        )
    )
}

impl Exchange<'_> {
    pub(super) fn acknowledge_prompt(&mut self) {
        if !std::mem::replace(&mut self.prompt_accepted, true) {
            self.turn.acknowledge_prompt();
        }
    }
}
