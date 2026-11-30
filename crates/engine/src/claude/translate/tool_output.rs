//! Content from a tool result that the thread can render without opening files.

use avcode_events::{Diff, DiffOperation, ToolCallContent, ToolKind};
use serde_json::Value;

use super::{string, tools};

pub(super) fn content(
    name: &str,
    input: Option<&Value>,
    result: Option<&Value>,
    metadata: &Value,
    failed: bool,
) -> Vec<ToolCallContent> {
    let mut output = Vec::new();
    if !failed && let Some(input) = input {
        output.extend(changes(name, input, metadata));
    }
    let result = result.unwrap_or(&Value::Null);
    if tools::kind(name) == ToolKind::Execute {
        output.extend(terminal(result, metadata));
    } else {
        output.extend(tools::result_text(result).map(text));
    }
    output.extend(
        references(result)
            .into_iter()
            .map(|reference| text(&reference)),
    );
    output
}

pub(super) fn raw(result: &Value) -> Option<String> {
    if result.is_string() {
        return Some(result.to_string());
    }
    let blocks = result.as_array()?;
    blocks.iter().all(|block| block["type"] == "text").then(|| {
        let text: Vec<_> = tools::result_text(result)
            .map(|text| serde_json::json!({ "type": "text", "text": text }))
            .collect();
        Value::Array(text).to_string()
    })
}

fn terminal(result: &Value, metadata: &Value) -> Vec<ToolCallContent> {
    let mut parts: Vec<&str> = tools::result_text(result).collect();
    for field in ["stdout", "stderr"] {
        if let Some(output) = string(metadata, field).filter(|text| !text.is_empty())
            && !parts.iter().any(|part| part.contains(output))
        {
            if parts.len() == 1 && output.starts_with(parts[0]) {
                parts[0] = output;
            } else {
                parts.push(output);
            }
        }
    }
    let mut output: Vec<_> = parts
        .into_iter()
        .map(|output| ToolCallContent::Terminal {
            exit_code: None,
            output: output.to_owned(),
        })
        .collect();
    if let Some(code) = exit_code(metadata) {
        if let Some(ToolCallContent::Terminal { exit_code, .. }) = output.last_mut() {
            *exit_code = Some(code);
        } else {
            output.push(ToolCallContent::Terminal {
                output: String::new(),
                exit_code: Some(code),
            });
        }
        let label = format!("Exit code {code}");
        output.push(text(&label));
    }
    output
}

pub(super) fn exit_code(metadata: &Value) -> Option<i64> {
    metadata["exit_code"]
        .as_i64()
        .or_else(|| metadata["exitCode"].as_i64())
}

fn changes(name: &str, input: &Value, metadata: &Value) -> Vec<ToolCallContent> {
    let path = string(input, "file_path");
    match name {
        "Edit" => path
            .and_then(|path| edit(path, input))
            .into_iter()
            .collect(),
        "MultiEdit" => path
            .into_iter()
            .flat_map(|path| {
                input["edits"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(move |change| edit(path, change))
            })
            .collect(),
        "Write" => string(input, "content")
            .map(|contents| match path {
                Some(path) if metadata["type"] == "create" => diff(path, None, contents),
                _ => text(contents),
            })
            .into_iter()
            .collect(),
        "NotebookEdit" => string(input, "new_source")
            .filter(|source| !source.is_empty())
            .map(text)
            .into_iter()
            .collect(),
        _ => Vec::new(),
    }
}

fn edit(path: &str, input: &Value) -> Option<ToolCallContent> {
    Some(diff(
        path,
        Some(string(input, "old_string")?),
        string(input, "new_string")?,
    ))
}

fn diff(path: &str, old: Option<&str>, new: &str) -> ToolCallContent {
    ToolCallContent::Diff(Diff {
        operation: Some(if old.is_some() {
            DiffOperation::Modified
        } else {
            DiffOperation::Created
        }),
        unified_patch: None,
        path: path.to_owned(),
        old_text: old.map(str::to_owned),
        new_text: new.to_owned(),
    })
}

fn text(value: &str) -> ToolCallContent {
    ToolCallContent::Text {
        text: value.to_owned(),
    }
}

fn references(result: &Value) -> Vec<String> {
    result
        .as_array()
        .into_iter()
        .flatten()
        .take(64)
        .flat_map(|block| {
            let entries: Vec<_> = match string(block, "type") {
                Some("tool_search_tool_search_result") => block["tool_references"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .take(16)
                    .filter_map(reference)
                    .collect(),
                _ => reference(block).into_iter().collect(),
            };
            entries
        })
        .take(64)
        .collect()
}

fn reference(block: &Value) -> Option<String> {
    match string(block, "type")? {
        "image" => Some(media("Image", block)),
        "document" => Some(media("Document", block)),
        "resource" | "resource_link" => {
            let resource = block.get("resource").unwrap_or(block);
            let name = label(resource, "name").or_else(|| label(resource, "title"));
            Some(name.map_or_else(
                || "Resource attachment".into(),
                |name| format!("Resource: {name}"),
            ))
        }
        "tool_reference" => label(block, "tool_name").map(|name| format!("Tool: {name}")),
        "web_search_result" => {
            let title = label(block, "title").unwrap_or_else(|| "Search result".into());
            Some(web_address(block).map_or_else(|| title.clone(), |url| format!("{title} ({url})")))
        }
        _ => None,
    }
}

fn media(kind: &str, block: &Value) -> String {
    match label(&block["source"], "media_type").or_else(|| label(block, "mimeType")) {
        Some(media_type) => format!("{kind} attachment ({media_type})"),
        None => format!("{kind} attachment"),
    }
}

fn web_address(block: &Value) -> Option<String> {
    let url = string(block, "url")?.split(['?', '#']).next()?;
    let (scheme, rest) = url.split_once("://")?;
    let authority = rest.split('/').next()?;
    (matches!(scheme, "http" | "https")
        && !authority.is_empty()
        && !authority.contains('@')
        && !url
            .bytes()
            .any(|byte| byte.is_ascii_whitespace() || byte.is_ascii_control()))
    .then(|| url.chars().take(512).collect())
}

fn label(value: &Value, key: &str) -> Option<String> {
    Some(
        string(value, key)?
            .lines()
            .next()?
            .chars()
            .take(160)
            .collect(),
    )
}
