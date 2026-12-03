//! Sanitizes process and protocol diagnostics before they leave the driver.

use std::sync::Arc;

use avcode_events::{PermissionMode, StopReason};
use serde_json::Value;

use crate::driver::DriverError;
use crate::harness_process::ProcessError;

#[derive(Debug)]
pub(super) enum Error {
    Process(Arc<ProcessError>),
    ReaderStopped,
    Timeout(&'static str),
    Protocol(&'static str),
    UnsupportedVersion,
    ToolServerUnsupported,
    ModeMismatch(&'static str),
    ModeRefused(&'static str),
    RecoverMode(PermissionMode),
    AlreadyRunning,
    ChoiceRejected,
    ActiveWriter,
    ArchivedSession,
    Rpc {
        method: &'static str,
        failure: Failure,
        missing_thread: bool,
    },
    TurnFailed(Failure),
    Saving(DriverError),
    Unsent(Box<Self>),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Failure {
    #[default]
    Other,
    SignedOut,
    Limit,
    Context,
    SessionBudget,
    Refusal,
    Sandbox,
    ProviderUnavailable,
    StreamDisconnected,
    ModelUnavailable,
}

impl Error {
    pub(super) fn rpc(method: &'static str, error: &Value) -> Self {
        let message = error["message"].as_str().unwrap_or_default();
        if matches!(method, "thread/start" | "thread/resume")
            && matches!(error["code"].as_i64(), Some(-32600 | -32602))
            && crate::tool_server::reports_unsupported(message, "mcp_servers")
        {
            return Self::ToolServerUnsupported;
        }
        if method == "thread/resume" && error["code"].as_i64() == Some(-32600) {
            if message.starts_with("thread ") && message.contains(" already has an active writer") {
                return Self::ActiveWriter;
            }
            if (message.starts_with("session ") && message.contains(" is archived"))
                || message.starts_with("no archived rollout found for thread id ")
            {
                return Self::ArchivedSession;
            }
        }
        if matches!(method, "thread/start" | "thread/resume" | "turn/start")
            && error["code"].as_i64() == Some(-32600)
            && mode_constraint(message)
        {
            return Self::ModeRefused(method);
        }
        if method == "turn/start" && rejected_choice(error, message) {
            return Self::ChoiceRejected;
        }
        let missing_thread = method == "thread/resume"
            && error["code"].as_i64() == Some(-32600)
            && (message.starts_with("no rollout found for thread id ")
                || message.starts_with("no rollout found for conversation id ")
                || message.starts_with("thread not found:"));
        Self::Rpc {
            method,
            failure: Failure::protocol(error),
            missing_thread,
        }
    }

    pub(super) fn missing_thread(&self) -> bool {
        matches!(
            self,
            Self::Rpc {
                missing_thread: true,
                ..
            }
        )
    }

    pub(super) fn into_driver_error(self) -> DriverError {
        let failure = match &self {
            Self::Rpc {
                failure: Failure::SignedOut,
                ..
            }
            | Self::TurnFailed(Failure::SignedOut) => Some(avcode_events::TurnFailure::SignIn),
            Self::Process(error) => process_failure(error),
            _ => None,
        };
        let message = match self {
            Self::Saving(error) => return error,
            Self::Unsent(error) => return error.into_driver_error(),
            Self::Process(error) => process_message(&error).into(),
            Self::ReaderStopped => "The Codex output reader stopped.".into(),
            Self::Timeout(method) => format!("Codex did not respond to {method} in time."),
            Self::Protocol(method) => format!("Codex returned an invalid response to {method}."),
            Self::UnsupportedVersion => format!(
                "To verify turn ownership, avcode needs released Codex v{0} or a build of a later version. Update the Codex CLI and resend your message.",
                crate::harness_version::MIN_CODEX_VERSION
            ),
            Self::ToolServerUnsupported => "Codex rejected the local tool server registration.".into(),
            Self::ChoiceRejected => "Codex rejected the chosen model or reasoning level.".into(),
            Self::AlreadyRunning => {
                "Codex was already running a turn. avcode stopped the process. Check for changes before resending your message.".into()
            }
            Self::ActiveWriter => {
                "This harness session is open in another Codex process. Close it there, then resend your message.".into()
            }
            Self::ArchivedSession => {
                "Codex could not reopen this archived harness session. Unarchive it in Codex, then resend your message.".into()
            }
            Self::ModeMismatch(method) | Self::ModeRefused(method) => {
                format!(
                    "Codex did not apply the requested permission mode for {method}. Check the Codex CLI settings."
                )
            }
            Self::RecoverMode(_) => "Codex reported a narrower permission mode. Resend your message to continue.".into(),
            Self::Rpc {
                method,
                failure: Failure::Other,
                ..
            } => {
                format!(
                    "Codex rejected {method}. Check the working folder and CLI settings, then try again."
                )
            }
            Self::Rpc { failure, .. } | Self::TurnFailed(failure) => failure.message().into(),
        };
        DriverError::classified(message, failure)
    }
}

fn rejected_choice(error: &Value, message: &str) -> bool {
    matches!(error["code"].as_i64(), Some(-32600 | -32602))
        && error["data"]["codexErrorInfo"].is_null()
        && error["codexErrorInfo"].is_null()
        && matches!(
            message.trim().to_ascii_lowercase().as_str(),
            "unknown model" | "invalid reasoning effort" | "invalid reasoning level"
        )
}

fn mode_constraint(message: &str) -> bool {
    let Some(detail) = message
        .strip_prefix("invalid thread settings override: ")
        .or_else(|| message.strip_prefix("failed to load configuration: "))
    else {
        return false;
    };
    [
        "approval_policy",
        "approvals_reviewer",
        "sandbox_mode",
        "permission_profile",
    ]
    .into_iter()
    .any(|field| detail.starts_with(&format!("invalid value for `{field}`:")))
}

impl From<ProcessError> for Error {
    fn from(error: ProcessError) -> Self {
        Self::Process(Arc::new(error))
    }
}

impl Failure {
    pub(super) fn protocol(value: &Value) -> Self {
        let info = value
            .get("codexErrorInfo")
            .or_else(|| value.pointer("/data/codexErrorInfo"));
        match info.and_then(Value::as_str) {
            Some("unauthorized") => Self::SignedOut,
            Some("contextWindowExceeded") => Self::Context,
            Some("sessionBudgetExceeded") => Self::SessionBudget,
            Some(
                "usageLimitExceeded"
                | "rateLimitExceeded"
                | "apiKeySpendLimitExceeded"
                | "projectSpendLimitExceeded"
                | "organizationSpendLimitExceeded",
            ) => Self::Limit,
            Some(
                "cyberPolicy" | "bioPolicy" | "misalignmentPolicyViolation" | "inferenceHookDenied",
            ) => Self::Refusal,
            Some("sandboxError") => Self::Sandbox,
            Some("modelNotFound") => Self::ModelUnavailable,
            Some(
                "serverOverloaded"
                | "flexUnavailable"
                | "policyCapacityUnavailable"
                | "internalServerError",
            ) => Self::ProviderUnavailable,
            _ => info
                .and_then(Self::transport)
                .unwrap_or_else(|| Self::text(value["message"].as_str().unwrap_or_default())),
        }
    }

    fn transport(info: &Value) -> Option<Self> {
        for (kind, category) in [
            ("httpConnectionFailed", Self::ProviderUnavailable),
            ("responseStreamConnectionFailed", Self::StreamDisconnected),
            ("responseStreamDisconnected", Self::StreamDisconnected),
            ("responseTooManyFailedAttempts", Self::StreamDisconnected),
        ] {
            if let Some(detail) = info.get(kind) {
                return Some(match detail["httpStatusCode"].as_u64() {
                    Some(401) => Self::SignedOut,
                    Some(404) if kind == "httpConnectionFailed" => Self::ModelUnavailable,
                    Some(429) => Self::Limit,
                    Some(503 | 529) => Self::ProviderUnavailable,
                    _ => category,
                });
            }
        }
        None
    }

    fn text(text: &str) -> Self {
        let text = text.to_ascii_lowercase();
        if [
            "not signed in",
            "not logged in",
            "authentication required",
            "login required",
            "please log in",
            "please sign in",
            "run codex login",
        ]
        .iter()
        .any(|part| text.contains(part))
        {
            Self::SignedOut
        } else if [
            "usage limit",
            "rate limit",
            "limit reached",
            "quota exceeded",
            "too many requests",
        ]
        .iter()
        .any(|part| text.contains(part))
        {
            Self::Limit
        } else {
            Self::Other
        }
    }

    pub(super) fn stop_reason(self) -> StopReason {
        match self {
            Self::Context => StopReason::ContextWindowExceeded,
            Self::Limit | Self::SessionBudget => StopReason::UsageLimit,
            Self::Refusal => StopReason::Refusal,
            _ => StopReason::Failed,
        }
    }

    pub(super) fn message(self) -> &'static str {
        match self {
            Self::SignedOut => {
                "Codex needs authentication. Sign in with the Codex CLI, then try again."
            }
            Self::Limit => "Codex reached a usage or rate limit. Try again when the limit resets.",
            Self::Context => "The conversation no longer fits the Codex model's context window.",
            Self::SessionBudget => "Codex reached the session usage limit.",
            Self::Refusal => "Codex declined to continue this turn.",
            Self::Sandbox => "The Codex sandbox prevented this turn from continuing.",
            Self::ProviderUnavailable => "Codex could not reach its provider. Try again shortly.",
            Self::StreamDisconnected => {
                "The Codex response stream disconnected. Resend your message to resume."
            }
            Self::ModelUnavailable => {
                "Codex could not reach the configured model. Check the model in Codex and try again."
            }
            Self::Other => "Codex reported a turn error. Try the turn again.",
        }
    }
}

fn process_failure(error: &ProcessError) -> Option<avcode_events::TurnFailure> {
    match error {
        ProcessError::Exit { stderr, .. }
            if Failure::text(&stderr.text()) == Failure::SignedOut =>
        {
            Some(avcode_events::TurnFailure::SignIn)
        }
        _ => error.launch_failure(),
    }
}

fn process_message(error: &ProcessError) -> &'static str {
    match error {
        ProcessError::Launch(reason) => reason.message(),
        ProcessError::Exit { stderr, status } => {
            let text = stderr.text();
            let failure = Failure::text(&text);
            log::debug!(
                "Codex exited: status={:?}, diagnostic={failure:?}, stderr_bytes={}",
                status.and_then(|status| status.code()),
                text.len()
            );
            if failure != Failure::Other {
                return failure.message();
            }
            "The Codex process exited. Send another message to resume the thread."
        }
        ProcessError::SetupBudget => "Codex sent too much output before the turn started.",
        ProcessError::LineLimit => "Codex sent an output line larger than 1 MiB.",
        ProcessError::Spawn(_) | ProcessError::MissingPipes => {
            "Could not start the Codex executable. Check the installation and working folder."
        }
        ProcessError::Read(_) | ProcessError::Wait(_) => {
            "The Codex process could not be read. Send another message to resume the thread."
        }
        ProcessError::Write(write) if write.may_have_written => {
            "Codex may have received part of a message. avcode closed the connection."
        }
        ProcessError::Encode(_) | ProcessError::Write(_) => {
            "avcode could not send a message to Codex."
        }
        ProcessError::WriteTimeout => "Codex stopped accepting messages.",
    }
}
