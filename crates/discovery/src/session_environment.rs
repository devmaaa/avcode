//! Inherited harness session markers and safe non-credential launch settings.

use std::env;
use std::ffi::{OsStr, OsString};

use crate::{safe_value, shell_names};

// The Claude markers are documented in the launch paths of T3 Code and Zeron.
// The Codex markers identify its enclosing app-server thread and client.
const SESSION_MARKERS: &[&str] = &[
    "CLAUDECODE",
    "CLAUDE_AGENT_SDK_VERSION",
    "CLAUDE_CODE_CHILD_SESSION",
    "CLAUDE_CODE_DESKTOP_APP_VERSION",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CODE_EXECPATH",
    "CLAUDE_CODE_HOST_SESSION_ID",
    "CLAUDE_CODE_MESSAGING_SOCKET",
    "CLAUDE_CODE_MESSAGING_TOKEN",
    "CLAUDE_CODE_SESSION_ATTENDED",
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_CODE_SSE_PORT",
    "CLAUDE_PID",
    "CODEX_THREAD_ID",
    "CODEX_INTERNAL_ORIGINATOR_OVERRIDE",
];

const INHERITED: &[&str] = &[
    "HOME",
    "USER",
    "LOGNAME",
    "SHELL",
    "TMPDIR",
    "TERM",
    "COLORTERM",
    "ZDOTDIR",
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "XDG_CACHE_HOME",
    "XDG_STATE_HOME",
    "CODEX_HOME",
    "CLAUDE_CONFIG_DIR",
    "GEMINI_CLI_HOME",
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_VERTEX",
    "CLAUDE_CODE_USE_FOUNDRY",
    "AWS_REGION",
    "AWS_DEFAULT_REGION",
    "CLOUD_ML_REGION",
    "ANTHROPIC_VERTEX_PROJECT_ID",
];

/// Read the supported non-credential settings the app already inherited.
pub fn inherited_variables() -> Vec<(OsString, OsString)> {
    shell_names()
        .chain(INHERITED.iter().copied())
        .filter_map(|name| {
            let value = env::var_os(name)?;
            safe_value(name, &value).then(|| (name.into(), value))
        })
        .collect()
}

pub(crate) fn is_nested(name: &OsStr) -> bool {
    name == "CLAUDECODE" || name == "CLAUDE_CODE_SESSION_ID"
}

pub(crate) fn for_launch(name: &OsStr, value: &OsStr, nested: bool) -> bool {
    if nested && name == "CLAUDE_EFFORT" {
        return false;
    }
    !SESSION_MARKERS.iter().any(|marker| name == *marker)
        && name.to_str().is_none_or(|name| safe_value(name, value))
}
