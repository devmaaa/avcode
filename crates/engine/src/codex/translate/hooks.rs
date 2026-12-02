//! Safe explanations for hooks that block or stop a Codex turn.

use serde_json::Value;

use super::{Activity, Translation, field, identity};

impl Activity {
    pub(super) fn hook_completed(&self, params: &Value) -> Translation {
        let run = &params["run"];
        let Some(id) = identity(run, "id") else {
            return Translation::notice("ignored a hook outcome without a run id");
        };
        let outcome = match field(run, "status") {
            "blocked" => "blocked",
            "stopped" => "stopped",
            _ => return Translation::default(),
        };
        let event = match field(run, "eventName") {
            "userPromptSubmit" => "prompt submission",
            "preModelRequest" => "the model request",
            "postModelRequest" => "the model response",
            "preToolUse" | "postToolUse" => "the tool call",
            "permissionRequest" => "the permission request",
            "preCompact" | "postCompact" => "context compaction",
            "sessionStart" => "session startup",
            "sessionEnd" => "session shutdown",
            "subagentStart" | "subagentStop" => "subagent activity",
            "stop" | "interrupt" => "the end of the turn",
            _ => "this turn",
        };
        self.notice_call(
            format!("hook:{id}").as_str(),
            format!("A Codex hook {outcome} {event}"),
        )
    }
}
