//! What app-server approval requests authorize.

use avcode_events::PermissionIssue as Issue;
use serde_json::Value;
use std::path::Path;

use crate::permission_contract::{conflict, keys, optional, path, text};

use super::Kind;

const COMMAND_FIELDS: &[&str] = &[
    "threadId",
    "turnId",
    "itemId",
    "startedAtMs",
    "kind",
    "approvalId",
    "environmentId",
    "reason",
    "networkApprovalContext",
    "command",
    "cwd",
    "commandActions",
    "proposedExecpolicyAmendment",
    "proposedNetworkPolicyAmendments",
    "availableDecisions",
    "additionalPermissions",
];

pub(in crate::codex) fn command(params: &Value) -> Result<(), Issue> {
    if conflict(params) {
        return Err(Issue::Invalid);
    }
    if params.get("kind").is_some_and(|kind| kind != "command") {
        return Err(Issue::Unsupported);
    }
    if !valid_environment(&params["environmentId"]) {
        return Err(Issue::Invalid);
    }
    let scope = &params["networkApprovalContext"];
    if !optional(scope, network) {
        return Err(Issue::Invalid);
    }
    if !optional(&params["additionalPermissions"], |value| {
        profile(value).is_ok()
    }) {
        return Err(Issue::Invalid);
    }
    if !optional(&params["availableDecisions"], decisions) {
        return Err(Issue::Invalid);
    }
    if params["command"].is_null() && network(scope) && optional(&params["cwd"], absolute) {
        return Ok(());
    }
    if params["command"].is_null() {
        return Err(Issue::MissingCommand);
    }
    if params["cwd"].is_null() {
        return Err(Issue::MissingFolder);
    }
    if !path(&params["command"]) || !absolute(&params["cwd"]) {
        return Err(Issue::Invalid);
    }
    Ok(())
}

fn decisions(value: &Value) -> bool {
    value.as_array().is_some_and(|items| {
        items.iter().all(|choice| {
            matches!(
                choice.as_str(),
                Some("accept" | "acceptForSession" | "decline" | "cancel")
            ) || (choice.as_object().is_some_and(|fields| fields.len() == 1)
                && (choice["acceptWithExecpolicyAmendment"].is_object()
                    || choice["applyNetworkPolicyAmendment"].is_object()))
        })
    })
}

fn network(scope: &Value) -> bool {
    keys(scope, &["host", "protocol"])
        && scope["host"].as_str().is_some_and(network_host)
        && matches!(
            scope["protocol"].as_str(),
            Some("http" | "https" | "socks5Tcp" | "socks5Udp")
        )
}

fn network_host(host: &str) -> bool {
    use std::net::{IpAddr, Ipv6Addr};
    if crate::permission_target::host(host).is_none() {
        return false;
    }
    if host.parse::<IpAddr>().is_ok() {
        return true;
    }
    if let Some(ip) = host.strip_prefix('[') {
        return ip.split_once(']').is_some_and(|(ip, port)| {
            ip.parse::<Ipv6Addr>().is_ok()
                && (port.is_empty() || port.strip_prefix(':').is_some_and(valid_port))
        });
    }
    let (domain, port) = host
        .rsplit_once(':')
        .map_or((host, None), |(domain, port)| (domain, Some(port)));
    port.is_none_or(valid_port)
        && domain
            .strip_suffix('.')
            .unwrap_or(domain)
            .split('.')
            .all(|label| {
                !label.is_empty()
                    && label.len() <= 63
                    && !label.starts_with('-')
                    && !label.ends_with('-')
                    && label
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            })
}

fn valid_port(value: &str) -> bool {
    value.parse::<u16>().is_ok_and(|port| port != 0)
}

pub(in crate::codex) fn file(params: &Value, has_patch: bool) -> Result<(), Issue> {
    if conflict(params) {
        return Err(Issue::Invalid);
    }
    if !optional(&params["grantRoot"], |root| {
        absolute(root)
            && root
                .as_str()
                .and_then(crate::permission_target::path)
                .is_some()
    }) {
        return Err(Issue::Invalid);
    }
    has_patch.then_some(()).ok_or(Issue::MissingFile)
}

pub(in crate::codex) fn additional(params: &Value) -> Result<Value, Issue> {
    if conflict(params) {
        return Err(Issue::Invalid);
    }
    if params["cwd"].is_null() {
        return Err(Issue::MissingFolder);
    }
    if !absolute(&params["cwd"]) || !valid_environment(&params["environmentId"]) {
        return Err(Issue::Invalid);
    }
    profile(&params["permissions"])
}

pub(in crate::codex) fn patch_shape(change: &Value) -> bool {
    let kind = &change["kind"];
    keys(change, &["path", "kind", "diff"])
        && keys(kind, &["type", "move_path"])
        && !conflict(change)
        && path(&change["path"])
        && change["diff"].as_str().is_some_and(|patch| {
            !patch.lines().any(|line| {
                line == "GIT binary patch"
                    || (line.starts_with("Binary files ") && line.ends_with(" differ"))
            })
        })
        && match kind["type"].as_str() {
            Some("add" | "delete") => kind.get("move_path").is_none(),
            Some("update") => {
                kind.get("move_path").is_some()
                    && optional(&kind["move_path"], path)
                    && (text(&change["diff"]) || !kind["move_path"].is_null())
            }
            _ => false,
        }
}

pub(in crate::codex) fn absolute(value: &Value) -> bool {
    path(value)
        && value
            .as_str()
            .is_some_and(|value| Path::new(value).is_absolute())
}

fn valid_environment(value: &Value) -> bool {
    optional(value, path)
}

fn profile(value: &Value) -> Result<Value, Issue> {
    if !keys(value, &["network", "fileSystem"]) || conflict(value) {
        return Err(Issue::Invalid);
    }
    let network = &value["network"];
    let filesystem = &value["fileSystem"];
    if !optional(network, |value| {
        keys(value, &["enabled"]) && value["enabled"].is_boolean()
    }) || !optional(filesystem, file_system)
    {
        return Err(Issue::Invalid);
    }
    let grants = network["enabled"] == true
        || ["read", "write"].iter().any(|key| {
            filesystem[*key]
                .as_array()
                .is_some_and(|items| !items.is_empty())
        })
        || filesystem["entries"].as_array().is_some_and(|items| {
            items
                .iter()
                .any(|entry| matches!(entry["access"].as_str(), Some("read" | "write")))
        });
    if !grants {
        return Err(Issue::Invalid);
    }
    let fields = value
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, value)| !value.is_null());
    Ok(Value::Object(
        fields
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect(),
    ))
}

fn file_system(value: &Value) -> bool {
    if !keys(value, &["read", "write", "entries", "globScanMaxDepth"]) {
        return false;
    }
    let paths = |value: &Value| {
        value
            .as_array()
            .is_some_and(|items| items.iter().all(absolute))
    };
    let entries = &value["entries"];
    optional(&value["read"], paths)
        && optional(&value["write"], paths)
        && value.get("globScanMaxDepth").is_none_or(Value::is_u64)
        && entries
            .as_array()
            .is_none_or(|entries| entries.iter().all(entry))
        && value.get("entries").is_none_or(Value::is_array)
        && (entries.is_null() || (value["read"].is_null() && value["write"].is_null()))
}

fn entry(value: &Value) -> bool {
    keys(value, &["path", "access"])
        && matches!(value["access"].as_str(), Some("read" | "write" | "deny"))
        && match value["path"]["type"].as_str() {
            Some("path") => {
                keys(&value["path"], &["type", "path"]) && absolute(&value["path"]["path"])
            }
            Some("glob_pattern") => {
                keys(&value["path"], &["type", "pattern"]) && path(&value["path"]["pattern"])
            }
            Some("special") => {
                keys(&value["path"], &["type", "value"]) && special_path(&value["path"]["value"])
            }
            _ => false,
        }
}

fn special_path(value: &Value) -> bool {
    match value["kind"].as_str() {
        Some("root" | "minimal" | "tmpdir" | "slash_tmp") => keys(value, &["kind"]),
        Some("project_roots") => {
            keys(value, &["kind", "subpath"]) && optional(&value["subpath"], path)
        }
        _ => false,
    }
}

const FILE_FIELDS: &[&str] = &[
    "threadId",
    "turnId",
    "itemId",
    "startedAtMs",
    "reason",
    "grantRoot",
];
const PROFILE_FIELDS: &[&str] = &[
    "threadId",
    "turnId",
    "itemId",
    "environmentId",
    "startedAtMs",
    "cwd",
    "reason",
    "permissions",
];
const ELICITATION_FIELDS: &[&str] = &[
    "threadId",
    "turnId",
    "serverName",
    "environmentId",
    "mode",
    "message",
    "requestedSchema",
    "_meta",
];
const USER_INPUT_FIELDS: &[&str] = &[
    "threadId",
    "turnId",
    "itemId",
    "questions",
    "isBlocking",
    "autoResolutionMs",
];

pub(in crate::codex) fn command_extras(params: &Value, include_null: bool) -> Value {
    crate::permission_contract::extras(params, COMMAND_FIELDS, include_null)
}

pub(in crate::codex) fn request_extras(kind: &Kind, params: &Value, include_null: bool) -> Value {
    let allowed = match kind {
        Kind::Command(_) => COMMAND_FIELDS,
        Kind::FileChange => FILE_FIELDS,
        Kind::AdditionalPermissions(_) => PROFILE_FIELDS,
        Kind::McpElicitation => ELICITATION_FIELDS,
        Kind::McpQuestion(_) => USER_INPUT_FIELDS,
    };
    crate::permission_contract::extras(params, allowed, include_null)
}

#[cfg(test)]
mod tests;
