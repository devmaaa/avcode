//! Inherited harness session markers and safe non-credential launch settings.

use std::env;
use std::ffi::{OsStr, OsString};

use crate::{Harness, safe_value, shell_names};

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
    read_variables(inherited_names())
}

fn read_variables(names: impl Iterator<Item = &'static str>) -> Vec<(OsString, OsString)> {
    names
        .filter_map(|name| {
            let value = env::var_os(name)?;
            safe_value(name, &value).then(|| (name.into(), value))
        })
        .collect()
}

fn inherited_names() -> impl Iterator<Item = &'static str> {
    shell_names().chain(INHERITED.iter().copied())
}

/// Read the inherited settings that can reach this harness.
pub fn inherited_variables_for(harness: Harness) -> Vec<(OsString, OsString)> {
    read_variables(inherited_names().filter(|name| for_harness(harness, name)))
}

/// Validate a setting in a launch environment.
pub fn launch_setting_allowed(harness: Harness, name: &OsStr, value: &OsStr) -> bool {
    name.to_str()
        .is_none_or(|name| for_harness(harness, name) && safe_value(name, value))
}

fn for_harness(harness: Harness, name: &str) -> bool {
    // Preserve the existing settings for drivers awaiting their first real run.
    harness != Harness::Codex
        || ![
            "AGY_",
            "ANTHROPIC_",
            "AWS_",
            "BEDROCK_",
            "CLAUDE",
            "CLOUD_ML_",
            "GEMINI_",
            "GOOGLE_",
            "VERTEX_",
        ]
        .iter()
        .any(|prefix| name.starts_with(prefix))
}

pub(crate) fn is_nested(name: &OsStr) -> bool {
    name == "CLAUDECODE" || name == "CLAUDE_CODE_SESSION_ID"
}

pub(crate) fn for_launch(harness: Harness, name: &OsStr, value: &OsStr, nested: bool) -> bool {
    if nested && name == "CLAUDE_EFFORT" {
        return false;
    }
    !SESSION_MARKERS.iter().any(|marker| name == *marker)
        && launch_setting_allowed(harness, name, value)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use crate::Environment;

    use super::*;

    #[test]
    fn pins_the_names_inherited_by_each_harness() {
        const COMMON: &str = "
            HOME PATH USER LOGNAME SHELL TMPDIR TERM COLORTERM ZDOTDIR
            XDG_CONFIG_HOME XDG_DATA_HOME XDG_CACHE_HOME XDG_STATE_HOME CODEX_HOME
            http_proxy HTTP_PROXY https_proxy HTTPS_PROXY all_proxy ALL_PROXY
            ftp_proxy FTP_PROXY no_proxy NO_PROXY
            SSL_CERT_FILE SSL_CERT_DIR NODE_EXTRA_CA_CERTS REQUESTS_CA_BUNDLE
            CURL_CA_BUNDLE GIT_SSL_CAINFO GIT_SSL_CAPATH PIP_CERT GRPC_DEFAULT_SSL_ROOTS_FILE_PATH
            LANG LANGUAGE LC_ALL LC_CTYPE LC_COLLATE LC_MESSAGES LC_MONETARY LC_NUMERIC
            LC_TIME LC_ADDRESS LC_IDENTIFICATION LC_MEASUREMENT LC_NAME LC_PAPER LC_TELEPHONE
        ";
        const LEGACY: &str = "
            CLAUDE_CONFIG_DIR GEMINI_CLI_HOME CLAUDE_CODE_USE_BEDROCK CLAUDE_CODE_USE_VERTEX
            CLAUDE_CODE_USE_FOUNDRY AWS_REGION AWS_DEFAULT_REGION CLOUD_ML_REGION
            ANTHROPIC_VERTEX_PROJECT_ID AWS_CA_BUNDLE
        ";
        let mut environment =
            Environment::macos("/stand-in-home".into(), vec![], "/stand-in-probes".into());
        // Exercise the same source names the app reads and the filter a child gets.
        environment.variables = inherited_names()
            .map(|name| (name.into(), "/stand-in-setting".into()))
            .collect();
        for (harness, extra) in [
            (Harness::Codex, ""),
            (Harness::ClaudeCode, LEGACY),
            (Harness::Antigravity, LEGACY),
        ] {
            let mut expected: Vec<_> = COMMON
                .split_whitespace()
                .chain(extra.split_whitespace())
                .map(OsString::from)
                .collect();
            expected.sort();
            let mut names: Vec<_> = environment
                .variables_for(harness, Path::new("/stand-in"), &[])
                .unwrap()
                .into_iter()
                .map(|(name, _)| name)
                .collect();
            names.sort();
            assert_eq!(names, expected, "{harness:?}");
        }
    }
}
