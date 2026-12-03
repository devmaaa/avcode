//! ACP v1 activity has a session id but no prompt id.

use serde_json::Value;

use super::{Exchange, protocol, session_id};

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
    pub(super) fn observe_prompt_update(&mut self, method: &str, params: &Value) {
        let update = &params["update"];
        if method != protocol::UPDATE
            || session_id(params) != Some(self.session)
            || !belongs_to_prompt(update)
        {
            return;
        }
        // ACP v1 supplies no prompt identity on these updates. They can
        // arrive from a prior prompt even while this prompt is running.
        self.progress.received(self.turn);
    }

    pub(super) fn acknowledge_prompt(&mut self) {
        if !std::mem::replace(&mut self.prompt_accepted, true) {
            self.turn.acknowledge_prompt();
        }
    }
}
