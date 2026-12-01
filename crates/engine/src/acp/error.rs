use std::sync::Arc;

use serde_json::Value;

use crate::driver::DriverError;
use crate::harness_process::ProcessError;

use super::protocol;

#[derive(Debug)]
pub(super) enum Error {
    Process(Arc<ProcessError>),
    ReaderStopped,
    PromptUnsent(Box<Self>),
    InvalidReply(&'static str),
    TimedOut(&'static str),
    ProtocolVersion(u64),
    ToolServerUnsupported,
    Rpc { method: &'static str, code: i64 },
    OutputBudget,
    ReplayBudget,
    CancelTimeout,
    NoPermissionMode,
    NoSavedPermissionModes,
    ModeMismatch,
    PromptFailed,
    UnreadableHistory,
    NativeQuestion(String),
    Engine(DriverError),
}

impl Error {
    pub(super) fn rpc(method: &'static str, code: i64, message: &Value) -> Self {
        if matches!(method, protocol::LOAD | protocol::RESUME | "session/new")
            && code == -32602
            && message["error"]["message"].as_str().is_some_and(|message| {
                crate::tool_server::reports_unsupported(message, "mcpservers")
            })
        {
            return Self::ToolServerUnsupported;
        }
        if matches!(method, protocol::LOAD | protocol::RESUME | protocol::PROMPT)
            && code == protocol::INTERNAL_ERROR
            && message["error"]["message"] == "failed to setup trajectory: file is not a database"
        {
            Self::UnreadableHistory
        } else {
            Self::Rpc { method, code }
        }
    }

    pub(super) fn disconnected(&self) -> bool {
        match self {
            Self::ReaderStopped => true,
            Self::Process(error) => match error.as_ref() {
                ProcessError::Exit { .. } => true,
                ProcessError::Write(error) => {
                    !error.line_sent && error.source.kind() == std::io::ErrorKind::BrokenPipe
                }
                _ => false,
            },
            _ => false,
        }
    }

    pub(super) fn prompt_unsent(&self) -> bool {
        matches!(self, Self::Process(error)
            if matches!(error.as_ref(), ProcessError::Write(write)
                if !write.line_sent && write.source.kind() == std::io::ErrorKind::BrokenPipe))
    }

    pub(super) fn into_driver_error(self, name: &str) -> DriverError {
        let message = match self {
            Self::Process(error) => process_detail(&error, name),
            Self::PromptUnsent(error) => return error.into_driver_error(name),
            Self::ReaderStopped => format!("{name}'s ACP reader stopped"),
            Self::InvalidReply(method) => format!("{name} sent an invalid ACP {method} response"),
            Self::TimedOut(method) => format!("{name} timed out waiting for ACP {method}"),
            Self::ProtocolVersion(version) => {
                format!("{name} returned ACP version {version}. avcode requires ACP version 1.")
            }
            Self::ToolServerUnsupported => {
                format!("{name} rejected the local tool server registration")
            }
            Self::Rpc {
                code: protocol::AUTH_REQUIRED,
                ..
            } => sign_in(name),
            Self::Rpc { method, code } => format!("{name} rejected ACP {method} (error {code})"),
            Self::CancelTimeout => {
                format!("{name} did not finish the ACP prompt after cancellation")
            }
            Self::OutputBudget => format!("{name} exceeded the stdout budget for one turn"),
            Self::ReplayBudget => format!(
                "{name} exceeded the stdout budget while replaying the saved harness session"
            ),
            Self::NoPermissionMode => {
                format!("{name} did not offer the requested permission mode or a narrower one")
            }
            Self::NoSavedPermissionModes => {
                format!("{name} did not report permission modes for the saved harness session")
            }
            Self::ModeMismatch => {
                format!("{name} did not confirm the ACP permission mode avcode requested")
            }
            Self::PromptFailed => format!(
                "{name} reported a prompt failure. Retry the prompt or check the {name} CLI."
            ),
            Self::UnreadableHistory => format!(
                "{name} could not read the saved harness session. Start a new thread to continue."
            ),
            Self::NativeQuestion(question) => {
                format!("{name} asked “{question}”. avcode cannot answer this question yet.")
            }
            Self::Engine(error) => return error,
        };
        DriverError::new(message)
    }
}

impl From<ProcessError> for Error {
    fn from(error: ProcessError) -> Self {
        Self::Process(Arc::new(error))
    }
}

impl From<DriverError> for Error {
    fn from(error: DriverError) -> Self {
        Self::Engine(error)
    }
}

fn process_detail(error: &ProcessError, name: &str) -> String {
    match error {
        ProcessError::Launch(reason) => reason.to_string(),
        ProcessError::Spawn(_) => {
            format!("Could not start {name}. Check the installed executable.")
        }
        ProcessError::MissingPipes => format!("Could not open {name}'s standard streams"),
        ProcessError::Read(_) => format!("Could not read {name} stdout"),
        ProcessError::Wait(_) => format!("Could not wait for {name}"),
        ProcessError::LineLimit => format!("{name} stdout line exceeded 1 MiB"),
        ProcessError::Exit { status, stderr } => exit_detail(name, *status, &stderr.text()),
        ProcessError::Encode(_) => format!("Could not encode a {name} ACP message"),
        ProcessError::Write(_) => format!("Could not write to {name} stdin"),
        ProcessError::WriteTimeout => format!("{name} did not read stdin (timed out)"),
    }
}

fn sign_in(name: &str) -> String {
    format!("{name} requires authentication. Sign in using the {name} CLI, then retry.")
}

fn exit_detail(name: &str, status: Option<std::process::ExitStatus>, stderr: &str) -> String {
    let text = stderr.to_ascii_lowercase();
    let contains = |phrases: &[&str]| phrases.iter().any(|phrase| text.contains(phrase));
    if contains(&[
        "not signed in",
        "not logged in",
        "authentication required",
        "login required",
        "please sign in",
        "please log in",
    ]) {
        sign_in(name)
    } else if contains(&[
        "usage limit",
        "rate limit",
        "quota exceeded",
        "too many requests",
    ]) {
        format!("{name} reached a usage or rate limit. Try again when the limit resets.")
    } else {
        status.map_or_else(
            || format!("{name} closed stdout before its ACP response"),
            |status| format!("{name} exited before its ACP response ({status})"),
        )
    }
}
