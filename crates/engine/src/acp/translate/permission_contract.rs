//! Permission evidence retained across sparse ACP tool updates.

use avcode_events::ToolKind;
use serde_json::Value;

use crate::permission_contract::{conflict, keys, path, text};

pub(super) const TOOL_FIELDS: &[&str] = &[
    "sessionUpdate",
    "toolCallId",
    "title",
    "name",
    "kind",
    "status",
    "content",
    "locations",
    "rawInput",
    "rawOutput",
];

#[derive(Debug, Default)]
pub(super) struct Evidence {
    name: Option<String>,
    kind: Option<ToolKind>,
    input: Option<Result<Vec<String>, &'static str>>,
    locations: Option<Result<Vec<String>, &'static str>>,
    diffs: Option<Result<Vec<String>, &'static str>>,
    ambiguous: bool,
}

impl Evidence {
    pub(super) fn update(&mut self, value: &Value, kind: Option<ToolKind>) {
        self.ambiguous |= !keys(value, TOOL_FIELDS) || conflict(value);
        if let Some(name) = value.get("name") {
            let name = valid_path(name).map(str::to_owned);
            if self.name.is_some() && self.name != name {
                self.ambiguous = true;
            }
            self.name = name;
        }
        if value.get("kind").is_some() {
            let kind = kind.filter(|_| {
                matches!(
                    value["kind"].as_str(),
                    Some(
                        "read"
                            | "edit"
                            | "delete"
                            | "move"
                            | "search"
                            | "execute"
                            | "think"
                            | "fetch"
                            | "switch_mode"
                            | "other"
                    )
                )
            });
            if self.kind.is_some() && self.kind != kind {
                self.ambiguous = true;
            }
            self.kind = kind;
        }
        if let Some(input) = value.get("rawInput") {
            self.input = Some(raw(self.kind, input));
        }
        if let Some(locations) = value.get("locations") {
            self.locations = Some(paths(locations));
        }
        if let Some(content) = value.get("content") {
            self.diffs = Some(diffs(content));
        }
    }

    pub(super) fn name(&self) -> &str {
        self.name.as_deref().unwrap_or_default()
    }

    pub(super) fn describe(&self) -> Result<(), &'static str> {
        if self.ambiguous {
            return Err("unknown or conflicting ACP tool fields");
        }
        if self.name.is_none() {
            return Err("missing ACP programmatic tool name");
        }
        let kind = self.kind.ok_or("missing or unknown ACP tool kind")?;
        let input = evidence(&self.input)?;
        let locations = evidence(&self.locations)?;
        let diffs = evidence(&self.diffs)?;
        if !consistent(input, locations)
            || !consistent(input, diffs)
            || !consistent(diffs, locations)
        {
            return Err("conflicting ACP tool paths");
        }
        let complete = match kind {
            ToolKind::Execute
            | ToolKind::Fetch
            | ToolKind::SwitchMode
            | ToolKind::Think
            | ToolKind::Other => self.input.is_some(),
            ToolKind::Read | ToolKind::Delete => !input.is_empty() || !locations.is_empty(),
            ToolKind::Search => self.input.is_some(),
            ToolKind::Edit => !diffs.is_empty(),
            ToolKind::Move => input.len() == 2,
            _ => false,
        };
        complete.then_some(()).ok_or("missing ACP action evidence")
    }
}

fn evidence<'a>(
    value: &'a Option<Result<Vec<String>, &'static str>>,
) -> Result<&'a [String], &'static str> {
    value
        .as_ref()
        .map_or(Ok(&[]), |value| value.as_deref().map_err(|error| *error))
}

fn consistent(a: &[String], b: &[String]) -> bool {
    a.is_empty()
        || b.is_empty()
        || a.iter().all(|path| b.contains(path))
        || b.iter().all(|path| a.contains(path))
}

fn valid_path(value: &Value) -> Option<&str> {
    value
        .as_str()
        .filter(|value| !value.trim().is_empty() && !value.contains('\0') && value.len() <= 4096)
}

fn absolute_path(value: &Value) -> Option<&str> {
    valid_path(value).filter(|path| std::path::Path::new(path).is_absolute())
}

fn paths(value: &Value) -> Result<Vec<String>, &'static str> {
    let items = value
        .as_array()
        .filter(|items| items.len() <= 32)
        .ok_or("invalid ACP locations")?;
    items
        .iter()
        .map(|location| {
            let line = location.get("line");
            if !keys(location, &["path", "line"])
                || line.is_some_and(|line| {
                    !line.is_null()
                        && !line
                            .as_u64()
                            .is_some_and(|n| n > 0 && u32::try_from(n).is_ok())
                })
            {
                return Err("invalid ACP location");
            }
            absolute_path(&location["path"])
                .map(str::to_owned)
                .ok_or("invalid ACP location path")
        })
        .collect()
}

fn diffs(value: &Value) -> Result<Vec<String>, &'static str> {
    let items = value.as_array().ok_or("invalid ACP content")?;
    items
        .iter()
        .filter(|part| part["type"] == "diff")
        .map(|part| {
            if !keys(part, &["type", "path", "oldText", "newText"])
                || !(part["oldText"].is_null() || part["oldText"].is_string())
                || !part["newText"].is_string()
            {
                return Err("invalid ACP diff");
            }
            absolute_path(&part["path"])
                .map(str::to_owned)
                .ok_or("invalid ACP diff path")
        })
        .take(33)
        .collect::<Result<Vec<_>, _>>()
        .and_then(|paths| {
            (paths.len() <= 32)
                .then_some(paths)
                .ok_or("too many ACP diff paths")
        })
}

fn raw(kind: Option<ToolKind>, input: &Value) -> Result<Vec<String>, &'static str> {
    let paths = match kind {
        Some(ToolKind::Execute) if execution(input) => vec![],
        Some(ToolKind::Read | ToolKind::Delete | ToolKind::Edit) => {
            let keys = ["path", "file_path", "AbsolutePath", "TargetFile"];
            if !crate::permission_contract::keys(input, &keys) {
                return Err("unknown ACP file input field");
            }
            vec![one_path(input, &keys)?]
        }
        Some(ToolKind::Move) if keys(input, &["from", "to"]) => {
            let from = one_path(input, &["from"])?;
            let to = one_path(input, &["to"])?;
            if from == to {
                return Err("identical ACP move paths");
            }
            vec![from, to]
        }
        Some(ToolKind::Search) if keys(input, &["pattern", "path"]) && text(&input["pattern"]) => {
            input
                .get("path")
                .map(|_| one_path(input, &["path"]))
                .transpose()?
                .into_iter()
                .collect()
        }
        Some(ToolKind::Fetch) if keys(input, &["url"]) && url(&input["url"]) => vec![],
        Some(ToolKind::Think) if keys(input, &["plan"]) && text(&input["plan"]) => vec![],
        Some(ToolKind::SwitchMode) if keys(input, &["mode"]) && text(&input["mode"]) => vec![],
        Some(ToolKind::Other) if !input.is_null() => vec![],
        _ => return Err("missing or invalid ACP raw input"),
    };
    Ok(paths)
}

fn one_path(input: &Value, keys: &[&str]) -> Result<String, &'static str> {
    let mut paths = keys.iter().filter_map(|key| input.get(*key));
    let path = paths
        .next()
        .and_then(absolute_path)
        .ok_or("missing ACP action path")?;
    if paths.any(|other| absolute_path(other) != Some(path)) {
        return Err("conflicting ACP action paths");
    }
    Ok(path.into())
}

fn execution(input: &Value) -> bool {
    const COMMAND: &[&str] = &["CommandLine", "commandLine", "command_line", "command"];
    const FOLDER: &[&str] = &["cwd", "Cwd"];
    if !keys(
        input,
        &[
            "CommandLine",
            "commandLine",
            "command_line",
            "command",
            "cwd",
            "Cwd",
            "WaitMsBeforeAsync",
            "SafeToAutoRun",
        ],
    ) || input
        .get("WaitMsBeforeAsync")
        .is_some_and(|value| !value.is_u64())
        || input
            .get("SafeToAutoRun")
            .is_some_and(|value| !value.is_boolean())
    {
        return false;
    }
    let mut commands = COMMAND.iter().filter_map(|key| input.get(*key));
    let Some(command) = commands.next().filter(|command| path(command)) else {
        return false;
    };
    commands.all(|other| other == command) && one_path(input, FOLDER).is_ok()
}

fn url(value: &Value) -> bool {
    path(value)
        && value.as_str().is_some_and(|s| {
            s.split_once("://").is_some_and(|(scheme, rest)| {
                matches!(scheme, "http" | "https")
                    && !rest.split('/').next().unwrap_or_default().is_empty()
            }) && !s
                .chars()
                .any(|ch| ch.is_whitespace() || ch.is_control() || ch == '\\')
        })
}

#[cfg(test)]
mod tests;
