//! Startup and session reports that do not establish prompt ownership.

use serde_json::Value;

use crate::claude::translate::string;

pub(super) fn settings_warning(value: &Value) -> Option<&'static str> {
    if value["type"] != "system"
        || value["subtype"] != "informational"
        || value["tag"] != "settings_not_in_effect"
        || value["level"] != "warning"
    {
        return None;
    }
    // Identify the settings categories without retaining the diagnostic, which
    // may describe a person's paths, hooks, or other private configuration.
    let content: String = string(value, "content")
        .unwrap_or_default()
        .chars()
        .take(4096)
        .flat_map(char::to_lowercase)
        .collect();
    let scope = (
        content.contains("permission"),
        content.contains("sandbox"),
        content.contains("hook"),
    );
    Some(match scope {
        (true, false, false) => "permission settings",
        (false, true, false) => "sandbox settings",
        (false, false, true) => "hook settings",
        (true, true, false) => "permission and sandbox settings",
        (true, false, true) => "permission and hook settings",
        (false, true, true) => "sandbox and hook settings",
        (true, true, true) => "permission, sandbox and hook settings",
        (false, false, false) => "settings reported during startup",
    })
}

pub(in crate::claude) fn writes_lost(value: &Value, session: &str) -> Option<&'static str> {
    if value["type"] != "system"
        || value["subtype"] != "session_writes_lost"
        || value["session_id"] != session
        || !matches!(string(value, "error_code"), Some("ENOSPC" | "EDQUOT"))
    {
        return None;
    }
    let lost = value["lost"].as_array()?;
    let transcript = lost.iter().take(16).any(|field| field == "transcript")
        && value["transcript_session_ids"]
            .as_array()
            .is_none_or(|ids| ids.iter().take(128).any(|id| id == session));
    let config = lost.iter().take(16).any(|field| field == "global_config");
    match (transcript, config) {
        (true, true) => Some(
            "Claude Code could not save its transcript and global configuration because disk space or quota ran out.",
        ),
        (true, false) => {
            Some("Claude Code could not save its transcript because disk space or quota ran out.")
        }
        (false, true) => Some(
            "Claude Code could not save its global configuration because disk space or quota ran out.",
        ),
        (false, false) => None,
    }
}

pub(super) fn mcp_failed(value: &Value, name: &str) -> bool {
    value["mcp_servers"].as_array().is_some_and(|servers| {
        servers.iter().take(512).any(|server| {
            server["name"] == name
                && matches!(
                    string(server, "status"),
                    Some("failed" | "disabled" | "needs-auth")
                )
        })
    })
}
