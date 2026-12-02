//! Safe display values for permission requests, independent of permission policy.

use avcode_events::{PermissionTarget, ToolCallId};

const COMMAND_BYTES: usize = 512;
const PATH_BYTES: usize = 4096;
const TOOL_REFERENCE_BYTES: usize = 1024;
const HOST_BYTES: usize = 253;

pub(crate) fn command(value: &str) -> Option<PermissionTarget> {
    let value = bounded(value, COMMAND_BYTES)?;
    if value.contains(['=', '$', '\x60', '@', '\\'])
        || value.split_ascii_whitespace().any(sensitive_word)
    {
        return None;
    }
    Some(PermissionTarget::CommandLine {
        command: value.to_owned(),
    })
}

fn sensitive_word(word: &str) -> bool {
    let word = word
        .trim_matches(|ch: char| !ch.is_ascii_alphanumeric())
        .to_ascii_lowercase();
    matches!(
        word.as_str(),
        "env" | "export" | "setenv" | "authorization" | "bearer" | "credential"
    ) || [
        "password", "passwd", "token", "api-key", "api_key", "secret",
    ]
    .iter()
    .any(|key| word.contains(key))
}

pub(crate) fn path(value: &str) -> Option<PermissionTarget> {
    let value = bounded(value, PATH_BYTES)?;
    Some(PermissionTarget::Path {
        path: value.to_owned(),
    })
}

pub(crate) fn diff(tool_call: &ToolCallId) -> Option<PermissionTarget> {
    bounded(&tool_call.0, TOOL_REFERENCE_BYTES)?;
    Some(PermissionTarget::Diff {
        tool_call: tool_call.clone(),
    })
}

pub(crate) fn host(value: &str) -> Option<PermissionTarget> {
    let value = bounded(value, HOST_BYTES)?;
    value
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || b".-:[]".contains(&byte))
        .then(|| PermissionTarget::NetworkHost {
            host: value.to_owned(),
        })
}

fn bounded(value: &str, max: usize) -> Option<&str> {
    (!value.trim().is_empty() && value.len() <= max && !value.chars().any(char::is_control))
        .then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn does_not_publish_environment_assignments_or_auth_arguments() {
        for line in [
            "TOKEN=fake printf hi",
            "curl -H 'Authorization: fake'",
            "echo $SECRET",
            "git --password pretend",
        ] {
            assert_eq!(command(line), None);
        }
        assert_eq!(command(&"x".repeat(COMMAND_BYTES + 1)), None);
        assert_eq!(host("user:pass@example.org"), None);
        assert!(command("printf hello").is_some());
    }
}
