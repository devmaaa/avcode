//! Bounded descriptions of what a Codex request asks the person to authorize.

use avcode_events::{ToolCallContent, UsageLimits, UsageWindow};
use serde_json::Value;

use super::{field, identity};

const DISPLAY_CHARS: usize = 512;
const UNSUPPORTED_INPUT: &str = "avcode cannot answer this request yet.";

pub(super) fn bounded(text: &str) -> String {
    let mut chars = text
        .chars()
        .filter(|char| !char.is_control() || *char == '\n');
    let mut text: String = chars.by_ref().take(DISPLAY_CHARS).collect();
    if chars.next().is_some() {
        text.push('…');
    }
    text
}

pub(super) fn command_has_scope(params: &Value) -> bool {
    [
        "approvalId",
        "reason",
        "networkApprovalContext",
        "additionalPermissions",
    ]
    .iter()
    .any(|key| !params[*key].is_null())
}

/// Preserve the exact executable input and scope alongside the display summary.
pub(super) fn approval_input(params: &Value) -> Option<String> {
    let input: std::collections::BTreeMap<_, _> = [
        "command",
        "cwd",
        "environmentId",
        "networkApprovalContext",
        "additionalPermissions",
        "permissions",
    ]
    .into_iter()
    .filter_map(|key| {
        params
            .get(key)
            .filter(|value| !value.is_null())
            .map(|value| (key, value))
    })
    .collect();
    if input.is_empty() {
        None
    } else {
        serde_json::to_string(&input).ok()
    }
}

pub(super) fn permission_scope(params: &Value) -> Vec<ToolCallContent> {
    let mut content = Vec::new();
    if let Some(cwd) = identity(params, "cwd") {
        content.push(text(format!("Working folder {}", bounded(cwd))));
    }
    let network = &params["networkApprovalContext"];
    if let Some(host) = identity(network, "host") {
        let protocol = identity(network, "protocol").unwrap_or("Network");
        content.push(text(format!(
            "{} access to {}",
            bounded(protocol),
            bounded(host)
        )));
    }
    let permissions = params
        .get("additionalPermissions")
        .or_else(|| params.get("permissions"));
    if let Some(permissions) = permissions {
        if permissions["network"]["enabled"] == true && network.is_null() {
            content.push(text("Network access requested".into()));
        }
        content.extend(filesystem_scope(&permissions["fileSystem"]));
    }
    if let Some(path) = identity(params, "grantRoot") {
        content.push(text(format!("Write access under {}", bounded(path))));
    }
    if let Some(reason) = identity(params, "reason") {
        content.push(text(bounded(reason)));
    }
    content
}

fn filesystem_scope(filesystem: &Value) -> Vec<ToolCallContent> {
    let mut lines = Vec::new();
    for (key, label) in [("read", "Read access"), ("write", "Write access")] {
        for path in filesystem[key]
            .as_array()
            .into_iter()
            .flatten()
            .take(8)
            .filter_map(Value::as_str)
        {
            lines.push(format!("{label} to {}", bounded(path)));
        }
    }
    for entry in filesystem["entries"]
        .as_array()
        .into_iter()
        .flatten()
        .take(16)
    {
        let label = match field(entry, "access") {
            "read" => "Read access",
            "write" => "Write access",
            "deny" => "Deny access",
            _ => "Unknown access",
        };
        let line = format!("{label} to {}", scope_path(&entry["path"]));
        if !lines.contains(&line) {
            lines.push(line);
        }
    }
    lines.into_iter().map(text).collect()
}

fn scope_path(path: &Value) -> String {
    let scope = &path["value"];
    let base = match field(path, "type") {
        "path" => field(path, "path"),
        "glob_pattern" => field(path, "pattern"),
        "special" => match field(scope, "kind") {
            "root" => "/ (entire filesystem)",
            "minimal" => "the minimal sandbox paths",
            "project_roots" => "the project roots",
            "tmpdir" => "the temporary folder",
            "slash_tmp" => "/tmp",
            "unknown" => field(scope, "path"),
            _ => "",
        },
        _ => "",
    };
    let base = if base.is_empty() {
        "an unknown path"
    } else {
        base
    };
    identity(scope, "subpath").map_or_else(
        || bounded(base),
        |subpath| format!("{} under {}", bounded(subpath), bounded(base)),
    )
}

pub(super) fn async_question(item: &Value) -> Option<Vec<ToolCallContent>> {
    let questions = item["questions"].as_array()?;
    if item["delivery"] != "async" || questions.is_empty() {
        return None;
    }
    let mut content = Vec::new();
    if let Some(prompt) = identity(item, "text") {
        content.push(text(bounded(prompt)));
    }
    for question in questions.iter().take(8) {
        let title = identity(question, "title")
            .filter(|title| Some(*title) != identity(item, "text"))
            .map_or_else(String::new, bounded);
        let choices = question["options"]
            .as_array()
            .into_iter()
            .flatten()
            .take(8)
            .filter_map(Value::as_str)
            .map(bounded)
            .collect::<Vec<_>>();
        if !title.is_empty() || !choices.is_empty() {
            content.push(text(describe_choices(&title, &choices)));
        }
    }
    content.push(text(UNSUPPORTED_INPUT.into()));
    Some(content)
}

fn describe_choices(prompt: &str, choices: &[String]) -> String {
    match (prompt.is_empty(), choices.is_empty()) {
        (_, true) => prompt.into(),
        (true, false) => format!("Choices include {}.", choices.join(", ")),
        (false, false) => format!("{prompt}\n\nChoices include {}.", choices.join(", ")),
    }
}

fn text(text: String) -> ToolCallContent {
    ToolCallContent::Text { text }
}

pub(super) fn search_results(results: &Value) -> Vec<ToolCallContent> {
    results
        .as_array()
        .into_iter()
        .flatten()
        .take(16)
        .filter_map(|entry| {
            let url = identity(entry, "url")?;
            if !(url.starts_with("https://") || url.starts_with("http://"))
                || url.len() > 2048
                || url.chars().any(|char| {
                    char.is_whitespace() || char.is_control() || matches!(char, '<' | '>')
                })
            {
                return None;
            }
            Some(if let Some(title) = identity(entry, "title") {
                text(format!("{}\n\n<{url}>", bounded(title)))
            } else {
                text(format!("<{url}>"))
            })
        })
        .collect()
}

pub(super) fn image_result(item: &Value) -> Vec<ToolCallContent> {
    if identity(item, "savedPath").is_none()
        && identity(item, "path").is_none()
        && identity(item, "result").is_some()
    {
        vec![text("Codex generated an image.".into())]
    } else {
        Vec::new()
    }
}

pub(super) fn dynamic_result(items: &Value) -> Vec<ToolCallContent> {
    items
        .as_array()
        .into_iter()
        .flatten()
        .take(16)
        .filter_map(|item| {
            let summary = match field(item, "type") {
                "inputText" | "text" => bounded(identity(item, "text")?),
                "inputImage" | "image" => "The tool returned an image.".into(),
                "resource" | "resource_link" | "resourceLink" => {
                    "The tool returned a resource.".into()
                }
                _ => return None,
            };
            Some(text(summary))
        })
        .collect()
}

pub(super) fn limit_windows(limits: &Value) -> UsageLimits {
    UsageLimits {
        primary: window(&limits["primary"]),
        secondary: window(&limits["secondary"]),
    }
}

fn window(value: &Value) -> Option<UsageWindow> {
    let window = UsageWindow {
        used_percent: value["usedPercent"]
            .as_f64()
            .filter(|used| (0.0..=100.0).contains(used)),
        window_minutes: value["windowDurationMins"].as_u64(),
        reset_at_ms: value["resetsAt"]
            .as_u64()
            .and_then(|seconds| seconds.checked_mul(1_000)),
    };
    (window != UsageWindow::default()).then_some(window)
}

pub(super) fn command_actions(actions: &Value) -> Vec<ToolCallContent> {
    actions
        .as_array()
        .into_iter()
        .flatten()
        .take(16)
        .filter_map(|action| {
            let description = match field(action, "type") {
                "read" => format!(
                    "Reads {}",
                    bounded(identity(action, "path").or_else(|| identity(action, "name"))?)
                ),
                "search" => identity(action, "query").map_or_else(
                    || "Searches files".into(),
                    |query| format!("Searches for {}", bounded(query)),
                ),
                "listFiles" => identity(action, "path").map_or_else(
                    || "Lists files".into(),
                    |path| format!("Lists files in {}", bounded(path)),
                ),
                _ => return None,
            };
            Some(text(description))
        })
        .collect()
}
