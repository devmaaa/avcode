//! Claude Code's can_use_tool input contracts.

use avcode_events::PermissionIssue as Issue;
use serde_json::Value;

use crate::permission_contract::{conflict, keys, path, text};

pub(super) const REQUEST_FIELDS: &[&str] = &[
    "subtype",
    "tool_name",
    "tool_use_id",
    "input",
    "permission_suggestions",
    "blocked_path",
    "decision_reason",
    "title",
    "description",
    "display_name",
    "agent_id",
];

type Field = (&'static str, fn(&Value) -> bool);

pub(super) fn describe(request: &Value, name: &str) -> Result<(), Issue> {
    if conflict(request) {
        return Err(Issue::Invalid);
    }
    if request
        .get("blocked_path")
        .is_some_and(|value| !value.is_null() && !path(value))
    {
        return Err(Issue::Invalid);
    }
    let input = &request["input"];
    if name
        .strip_prefix("mcp__")
        .and_then(|name| name.split_once("__"))
        .is_some_and(|(server, tool)| !server.is_empty() && !tool.is_empty())
        && path(&request["tool_name"])
        && input.is_object()
    {
        return Ok(());
    }
    if name.is_empty() {
        return Err(Issue::MissingToolName);
    }
    let (required, optional) = fields(name).ok_or(Issue::Unsupported)?;
    let input = input.as_object().ok_or(if input.is_null() {
        Issue::MissingInput
    } else {
        Issue::Invalid
    })?;
    for (key, check) in required {
        if !input.get(*key).is_some_and(check) {
            return Err(if input.contains_key(*key) {
                Issue::Invalid
            } else {
                match *key {
                    "command" => Issue::MissingCommand,
                    "file_path" | "notebook_path" => Issue::MissingFile,
                    "url" => Issue::MissingUrl,
                    _ => Issue::MissingInput,
                }
            });
        }
    }
    for (key, value) in input {
        if required.iter().any(|(name, _)| name == key) {
            continue;
        }
        let Some((_, check)) = optional.iter().find(|(name, _)| name == key) else {
            return Err(Issue::Unsupported);
        };
        if !check(value) {
            return Err(Issue::Invalid);
        }
    }
    Ok(())
}

fn fields(name: &str) -> Option<(&'static [Field], &'static [Field])> {
    Some(match name {
        "Bash" | "PowerShell" => (
            &[("command", path)],
            &[
                ("description", string),
                ("timeout", unsigned),
                ("run_in_background", boolean),
                ("dangerouslyDisableSandbox", boolean),
            ],
        ),
        "Read" => (
            &[("file_path", path)],
            &[("offset", unsigned), ("limit", positive), ("pages", text)],
        ),
        "Write" => (&[("file_path", path), ("content", string)], &[]),
        "Edit" => (EDIT, &[("replace_all", boolean)]),
        "MultiEdit" => (&[("file_path", path), ("edits", edits)], &[]),
        "NotebookRead" => (&[("notebook_path", path)], &[]),
        "NotebookEdit" => (
            &[("notebook_path", path), ("new_source", string)],
            &[
                ("cell_id", text),
                ("cell_type", cell_type),
                ("edit_mode", edit_mode),
            ],
        ),
        "Glob" => (&[("pattern", text)], &[("path", path)]),
        "Grep" => (
            &[("pattern", text)],
            &[
                ("path", path),
                ("glob", text),
                ("type", text),
                ("output_mode", output_mode),
                ("-A", unsigned),
                ("-B", unsigned),
                ("-C", unsigned),
                ("context", unsigned),
                ("-n", boolean),
                ("-i", boolean),
                ("multiline", boolean),
                ("head_limit", unsigned),
                ("offset", unsigned),
            ],
        ),
        "ToolSearch" => (&[("query", text)], &[("max_results", positive)]),
        "WebFetch" => (&[("url", url), ("prompt", text)], &[]),
        "WebSearch" | "web_search" => (
            &[("query", text)],
            &[("allowed_domains", strings), ("blocked_domains", strings)],
        ),
        _ => return other_fields(name),
    })
}

fn other_fields(name: &str) -> Option<(&'static [Field], &'static [Field])> {
    Some(match name {
        "Agent" | "Task" => (
            &[("prompt", text), ("description", text)],
            &[
                ("subagent_type", text),
                ("model", text),
                ("resume", text),
                ("run_in_background", boolean),
                ("isolation", text),
                ("name", text),
                ("team_name", text),
                ("mode", text),
            ],
        ),
        "TodoWrite" => (&[("todos", todos)], &[]),
        "TaskCreate" => (
            &[("subject", text), ("description", text)],
            &[("activeForm", text), ("metadata", object)],
        ),
        "TaskGet" => (&[("taskId", text)], &[]),
        "TaskUpdate" => (
            &[("taskId", text)],
            &[
                ("subject", text),
                ("description", text),
                ("activeForm", text),
                ("status", task_status),
                ("owner", string),
                ("metadata", object),
                ("addBlocks", strings),
                ("addBlockedBy", strings),
            ],
        ),
        "TaskList" | "EnterPlanMode" => (&[], &[]),
        "ExitPlanMode" => (
            &[],
            &[
                ("plan", text),
                ("planFilePath", path),
                ("allowedPrompts", allowed_prompts),
            ],
        ),
        "TaskOutput" => (
            &[("task_id", text)],
            &[("block", boolean), ("timeout", unsigned)],
        ),
        "TaskStop" => (&[("task_id", text)], &[]),
        "Skill" => (&[("skill", text)], &[("args", string)]),
        _ => return None,
    })
}

const EDIT: &[Field] = &[
    ("file_path", path),
    ("old_string", string),
    ("new_string", string),
];

fn edits(value: &Value) -> bool {
    value.as_array().is_some_and(|items| {
        !items.is_empty()
            && items.iter().all(|item| {
                keys(item, &["old_string", "new_string", "replace_all"])
                    && string(&item["old_string"])
                    && string(&item["new_string"])
                    && item.get("replace_all").is_none_or(boolean)
            })
    })
}

fn allowed_prompts(value: &Value) -> bool {
    value.as_array().is_some_and(|items| {
        items.iter().all(|item| {
            keys(item, &["tool", "prompt"]) && item["tool"] == "Bash" && text(&item["prompt"])
        })
    })
}

fn todos(value: &Value) -> bool {
    value.as_array().is_some_and(|items| {
        items.iter().all(|item| {
            keys(item, &["content", "activeForm", "status"])
                && text(&item["content"])
                && text(&item["activeForm"])
                && matches!(
                    item["status"].as_str(),
                    Some("pending" | "in_progress" | "completed")
                )
        })
    })
}

fn string(value: &Value) -> bool {
    value.is_string()
}
fn unsigned(value: &Value) -> bool {
    value.is_u64()
}
fn positive(value: &Value) -> bool {
    value.as_u64().is_some_and(|n| n > 0)
}
fn boolean(value: &Value) -> bool {
    value.is_boolean()
}
fn object(value: &Value) -> bool {
    value.is_object()
}
fn strings(value: &Value) -> bool {
    value.as_array().is_some_and(|items| items.iter().all(text))
}
fn url(value: &Value) -> bool {
    value
        .as_str()
        .and_then(super::permission::fetch_host)
        .is_some()
}
fn cell_type(value: &Value) -> bool {
    matches!(value.as_str(), Some("code" | "markdown"))
}
fn edit_mode(value: &Value) -> bool {
    matches!(value.as_str(), Some("replace" | "insert" | "delete"))
}
fn output_mode(value: &Value) -> bool {
    matches!(
        value.as_str(),
        Some("content" | "files_with_matches" | "count")
    )
}
fn task_status(value: &Value) -> bool {
    matches!(
        value.as_str(),
        Some("pending" | "in_progress" | "completed" | "deleted")
    )
}

#[cfg(test)]
mod tests;
