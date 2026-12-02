//! Claude Code launch arguments. Process groups and stdio live in the engine's
//! harness process module.

use tokio::process::Command;

use super::{ClaudeConfig, Mode};
use crate::harness_process::{LaunchPlan, Process, ProcessError, ProcessGroups, Reader};

// The base command and explicit permission mode follow pandacode's driver.
const ARGS: &[&str] = &[
    "-p",
    "--input-format",
    "stream-json",
    "--output-format",
    "stream-json",
    "--include-partial-messages",
    "--verbose",
    "--permission-prompt-tool",
    "stdio",
    "--replay-user-messages",
];

// Zeron and T3 Code document these markers left by an enclosing Claude session.
const SESSION_VARIABLES: &[&str] = &[
    "CLAUDECODE",
    "CLAUDE_AGENT_SDK_VERSION",
    "CLAUDE_CODE_CHILD_SESSION",
    "CLAUDE_CODE_DESKTOP_APP_VERSION",
    "CLAUDE_CODE_EXECPATH",
    "CLAUDE_CODE_HOST_SESSION_ID",
    "CLAUDE_CODE_MESSAGING_SOCKET",
    "CLAUDE_CODE_MESSAGING_TOKEN",
    "CLAUDE_CODE_SESSION_ATTENDED",
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_CODE_SSE_PORT",
    "CLAUDE_PID",
];

pub(super) fn spawn(
    config: &ClaudeConfig,
    directory: &std::path::Path,
    groups: &ProcessGroups,
    mode: Mode,
    (id, resume): (&str, bool),
    tool_server: Option<(&crate::tool_server::Registration, &std::path::Path)>,
) -> Result<(Process, Reader), ProcessError> {
    Process::launch(
        groups,
        avcode_events::Harness::ClaudeCode,
        config.launch.as_ref(),
        &config.executable,
        |plan| {
            let mut command = launch_command(config, directory, plan);
            command
                .args(ARGS)
                .args(["--permission-mode", mode.argument()]);
            if let Some((registration, config)) = tool_server {
                // dontAsk can deny tools before it sends any permission callback.
                command
                    .arg("--mcp-config")
                    .arg(config)
                    .arg("--allowedTools")
                    .args(registration.claude_tool_names());
            }
            if resume {
                // The equals form keeps a saved value from being parsed as a flag.
                command.arg(format!("--resume={id}"));
            } else {
                command.args(["--session-id", id]);
            }
            command
        },
    )
}

fn launch_command(
    config: &ClaudeConfig,
    directory: &std::path::Path,
    plan: Option<&LaunchPlan>,
) -> Command {
    let mut command = Command::new(plan.map_or(&config.executable, |plan| &plan.executable));
    let environment = plan
        .map(|plan| &plan.variables)
        .or(config.environment.as_ref());
    let nested = match environment {
        Some(environment) => {
            command.env_clear().envs(environment.iter().cloned());
            environment
                .iter()
                .any(|(key, _)| key == "CLAUDECODE" || key == "CLAUDE_CODE_SESSION_ID")
        }
        None => false,
    };
    if nested {
        command.env_remove("CLAUDE_EFFORT");
    }
    for name in SESSION_VARIABLES {
        command.env_remove(name);
    }
    // Zeron demonstrates identifying a client through this entrypoint.
    command
        .env("CLAUDE_CODE_ENTRYPOINT", "avcode")
        .current_dir(directory);
    command
}

#[cfg(all(test, unix))]
mod tests {
    use std::ffi::{OsStr, OsString};

    use super::*;

    #[tokio::test]
    async fn an_explicit_environment_preserves_user_variables_and_scrubs_session_markers() {
        let directory = tempfile::tempdir().unwrap();
        let config = ClaudeConfig::new("/usr/bin/env").environment(
            SESSION_VARIABLES
                .iter()
                .map(|name| (OsString::from(name), OsString::from("enclosing")))
                .chain([
                    (
                        OsString::from("ANTHROPIC_API_KEY"),
                        OsString::from("chosen"),
                    ),
                    (OsString::from("CLAUDE_EFFORT"), OsString::from("enclosing")),
                    (
                        OsString::from("CLAUDE_CODE_ENTRYPOINT"),
                        OsString::from("enclosing"),
                    ),
                ])
                .collect(),
        );
        let mut command = launch_command(&config, directory.path(), None);
        let changes: std::collections::HashMap<_, _> = command.as_std().get_envs().collect();
        assert_eq!(
            changes[OsStr::new("CLAUDE_CODE_ENTRYPOINT")],
            Some(OsStr::new("avcode"))
        );
        assert_eq!(
            changes[OsStr::new("ANTHROPIC_API_KEY")],
            Some(OsStr::new("chosen"))
        );
        for &name in SESSION_VARIABLES {
            assert_eq!(changes.get(OsStr::new(name)).copied().flatten(), None);
        }
        assert_eq!(
            changes.get(OsStr::new("CLAUDE_EFFORT")).copied().flatten(),
            None
        );
        // Exercise the actual environment with a program that only prints its environment.
        let (process, mut reader) =
            Process::spawn(&ProcessGroups::default(), &mut command).unwrap();
        let mut lines = Vec::new();
        while let Ok(line) = reader.receive().await {
            lines.push(String::from_utf8(line).unwrap());
        }
        drop(process);
        lines.sort();
        assert_eq!(
            lines,
            ["ANTHROPIC_API_KEY=chosen", "CLAUDE_CODE_ENTRYPOINT=avcode"]
        );
    }
}
