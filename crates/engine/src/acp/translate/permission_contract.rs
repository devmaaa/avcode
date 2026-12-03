//! Permission evidence retained across sparse ACP tool updates.

use avcode_events::{PermissionIssue as Issue, ToolKind};
use serde_json::Value;

use crate::permission_contract::{conflict, extras, keys, path, text};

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
    "_meta",
    super::super::permission::REQUEST_EXTRAS,
];

#[derive(Debug, Default)]
pub(super) struct Evidence {
    name: Option<String>,
    kind: Option<ToolKind>,
    input: Option<Value>,
    extra: serde_json::Map<String, Value>,
    locations: Option<Result<Vec<String>, Issue>>,
    diffs: Option<Result<DiffEvidence, Issue>>,
    ambiguous: bool,
}

impl Evidence {
    pub(super) fn update(&mut self, value: &Value, kind: Option<ToolKind>) {
        let extra = extras(value, TOOL_FIELDS, false);
        self.ambiguous |= !value.is_object()
            || super::super::permission::permission_conflict(value)
            || (extra.as_object().is_some_and(|fields| !fields.is_empty())
                && ["rawInput", "locations", "content"]
                    .iter()
                    .all(|key| value[*key].is_null()));
        if let Value::Object(extra) = extra
            && !extra.is_empty()
        {
            self.extra.extend(extra);
            let retained = Value::Object(std::mem::take(&mut self.extra));
            // A call can accumulate fields across sparse frames. Bound the
            // retained evidence to the same order of size as one wire frame.
            if retained.to_string().len() <= 1024 * 1024 {
                if let Value::Object(retained) = retained {
                    self.extra = retained;
                }
            } else {
                self.ambiguous = true;
            }
        }
        if let Some(name) = value.get("name") {
            let name = valid_path(name).map(str::to_owned);
            if name.is_none() || (self.name.is_some() && self.name != name) {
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
            self.input = Some(input.clone());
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

    pub(super) fn extras(&self) -> Value {
        Value::Object(self.extra.clone())
    }

    pub(super) fn session_folder<'a>(&self, folder: Option<&'a str>) -> Option<(&'a str, bool)> {
        let input = self.input.as_ref()?.as_object()?;
        let is_command = COMMAND
            .iter()
            .any(|key| input.get(*key).is_some_and(|value| !value.is_null()));
        if self.kind != Some(ToolKind::Execute)
            || !is_command
            || FOLDER.iter().any(|key| input.contains_key(*key))
        {
            return None;
        }
        let inherited = input
            .keys()
            .all(|key| COMMAND.contains(&key.as_str()) || EXECUTE_OPTIONS.contains(&key.as_str()));
        Some((folder?, inherited))
    }

    pub(super) fn describe(&self, folder: Option<&str>) -> Result<(), Issue> {
        if self.ambiguous {
            return Err(Issue::Invalid);
        }
        let kind = self.kind.ok_or(Issue::Unsupported)?;
        let input = self.input.as_ref().map(raw_input).transpose()?;
        let locations = evidence(&self.locations)?;
        let diffs = self
            .diffs
            .as_ref()
            .map(|value| value.as_ref().map_err(|issue| *issue))
            .transpose()?;
        let diff_paths = diffs.map_or(&[][..], |diffs| diffs.paths.as_slice());
        let input = input.unwrap_or(&Value::Null);
        let paths = match kind {
            ToolKind::Read | ToolKind::Delete | ToolKind::Edit => {
                one_path(input, FILE)?.into_iter().collect()
            }
            ToolKind::Move => {
                let from = one_path(input, &["from"])?.ok_or(Issue::MissingFile)?;
                let to = one_path(input, &["to"])?.ok_or(Issue::MissingFile)?;
                if from == to {
                    return Err(Issue::Invalid);
                }
                vec![from, to]
            }
            ToolKind::Search => one_path(input, &["path"])?.into_iter().collect(),
            _ => Vec::new(),
        };
        if !consistent(&paths, locations)
            || !consistent(&paths, diff_paths)
            || !consistent(diff_paths, locations)
        {
            return Err(Issue::Invalid);
        }
        match kind {
            ToolKind::Execute => execution(input, folder),
            ToolKind::Read | ToolKind::Delete => require(
                !paths.is_empty() || !locations.is_empty(),
                Issue::MissingFile,
            ),
            ToolKind::Edit => {
                let replacement = checked(input, "old_string", Value::is_string)?
                    & checked(input, "new_string", Value::is_string)?;
                let write = checked(input, "content", Value::is_string)?;
                checked(input, "replace_all", Value::is_boolean)?;
                require(
                    diffs.is_some_and(|diffs| diffs.has_change)
                        || ((!paths.is_empty() || !locations.is_empty()) && (replacement || write)),
                    Issue::MissingInput,
                )
            }
            ToolKind::Move => Ok(()),
            ToolKind::Search => require(checked(input, "pattern", text)?, Issue::MissingInput),
            ToolKind::Fetch => require(checked(input, "url", url)?, Issue::MissingUrl),
            ToolKind::SwitchMode => {
                let mode = checked(input, "mode", text)?;
                let plan = checked(input, "plan", text)?;
                require(mode || plan, Issue::MissingInput)
            }
            ToolKind::Think => require(checked(input, "plan", text)?, Issue::MissingInput),
            ToolKind::Other => require(
                self.name.is_some() || !input.is_null(),
                Issue::MissingToolName,
            ),
            _ => Err(Issue::Unsupported),
        }
    }
}

fn require(present: bool, missing: Issue) -> Result<(), Issue> {
    present.then_some(()).ok_or(missing)
}

fn evidence(value: &Option<Result<Vec<String>, Issue>>) -> Result<&[String], Issue> {
    value
        .as_ref()
        .map_or(Ok(&[]), |value| value.as_deref().map_err(|error| *error))
}

fn raw_input(input: &Value) -> Result<&Value, Issue> {
    (!input.is_null() && !conflict(input))
        .then_some(input)
        .ok_or(Issue::Invalid)
}

fn checked(input: &Value, field: &str, valid: fn(&Value) -> bool) -> Result<bool, Issue> {
    match input.get(field) {
        Some(value) if valid(value) => Ok(true),
        Some(_) => Err(Issue::Invalid),
        None => Ok(false),
    }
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

fn paths(value: &Value) -> Result<Vec<String>, Issue> {
    let items = value
        .as_array()
        .filter(|items| items.len() <= 32)
        .ok_or(Issue::Invalid)?;
    items
        .iter()
        .map(|location| {
            let line = location.get("line");
            if !keys(location, &["path", "line", "_meta"])
                || line.is_some_and(|line| {
                    !line.is_null()
                        && !line
                            .as_u64()
                            .is_some_and(|n| n > 0 && u32::try_from(n).is_ok())
                })
            {
                return Err(Issue::Invalid);
            }
            absolute_path(&location["path"])
                .map(str::to_owned)
                .ok_or(Issue::Invalid)
        })
        .collect()
}

#[derive(Debug, Default)]
struct DiffEvidence {
    paths: Vec<String>,
    has_change: bool,
}

fn diffs(value: &Value) -> Result<DiffEvidence, Issue> {
    let items = value.as_array().ok_or(Issue::Invalid)?;
    items
        .iter()
        .filter(|part| part["type"] == "diff")
        .map(|part| {
            if !keys(part, &["type", "path", "oldText", "newText", "_meta"])
                || !(part["oldText"].is_null() || part["oldText"].is_string())
                || !part["newText"].is_string()
            {
                return Err(Issue::Invalid);
            }
            absolute_path(&part["path"])
                .map(|path| {
                    (
                        path.to_owned(),
                        !part["oldText"].is_null() || part["newText"] != "",
                    )
                })
                .ok_or(Issue::Invalid)
        })
        .take(33)
        .collect::<Result<Vec<_>, _>>()
        .and_then(|paths| {
            if paths.len() > 32 {
                return Err(Issue::Invalid);
            }
            // An empty creation can also be a placeholder for an agent-specific patch.
            // Keep its path for consistency checks, and require the action in raw input.
            let has_change = !paths.is_empty() && paths.iter().all(|(_, change)| *change);
            Ok(DiffEvidence {
                paths: paths.into_iter().map(|(path, _)| path).collect(),
                has_change,
            })
        })
}

const FILE: &[&str] = &["path", "file_path", "AbsolutePath", "TargetFile"];
const COMMAND: &[&str] = &["CommandLine", "commandLine", "command_line", "command"];
const FOLDER: &[&str] = &["cwd", "Cwd"];
const EXECUTE_OPTIONS: &[&str] = &[
    "WaitMsBeforeAsync",
    "SafeToAutoRun",
    "description",
    "timeout",
    "run_in_background",
    "dangerouslyDisableSandbox",
];

fn one_path(input: &Value, keys: &[&str]) -> Result<Option<String>, Issue> {
    let mut paths = keys.iter().filter_map(|key| input.get(*key));
    let Some(first) = paths.next() else {
        return Ok(None);
    };
    let path = absolute_path(first).ok_or(Issue::Invalid)?;
    if paths.any(|other| absolute_path(other) != Some(path)) {
        return Err(Issue::Invalid);
    }
    Ok(Some(path.into()))
}

fn execution(input: &Value, folder: Option<&str>) -> Result<(), Issue> {
    checked(input, "WaitMsBeforeAsync", Value::is_u64)?;
    checked(input, "SafeToAutoRun", Value::is_boolean)?;
    let cwd = one_path(input, FOLDER)?;
    let mut commands = COMMAND.iter().filter_map(|key| input.get(*key));
    let Some(command) = commands.next() else {
        // Some ACP agents report an MCP invocation as execute. The raw input
        // contains the action independently of the optional ACP tool name.
        let server = checked(input, "server", path)?;
        let tool = checked(input, "tool", path)?;
        let arguments = checked(input, "arguments", Value::is_object)?;
        require(server && tool && arguments, Issue::MissingCommand)?;
        return require(cwd.is_none(), Issue::Invalid);
    };
    if !path(command)
        || commands.any(|other| other != command)
        || ["server", "tool", "arguments"]
            .iter()
            .any(|key| input.get(*key).is_some())
    {
        return Err(Issue::Invalid);
    }
    require(cwd.is_some() || folder.is_some(), Issue::MissingFolder)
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
