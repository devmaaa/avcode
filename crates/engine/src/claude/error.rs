//! The decisions a Claude session can make about a failed exchange.

use std::sync::Arc;

use crate::driver::DriverError;
use crate::harness_process::ProcessError;

#[derive(Debug)]
pub(super) enum Error {
    Process(Arc<ProcessError>),
    ReaderStopped,
    InitializeTimeout,
    InitializeRejected,
    ModeMismatch,
    SettingsNotApplied(&'static str),
    ModeNarrower(super::Mode),
    ModeRejected,
    ModeTimeout,
    MissingResume,
    PromptNotStarted,
    PromptUncertain,
    PromptUncertainSignIn,
    PromptNotSent(Box<Self>),
    TurnFailed(DriverError),
    Saving(DriverError),
}

impl Error {
    pub(super) fn tool_server_unsupported(&self) -> bool {
        matches!(self, Self::Process(error)
        if matches!(error.as_ref(), ProcessError::Exit { status: Some(status), stderr }
            if !status.success()
                && stderr.text().lines().any(|line| {
                    crate::tool_server::reports_unsupported(line, "--mcp-config")
                        || crate::tool_server::reports_unsupported(line, "--allowedtools")
                })))
    }

    pub(super) fn after_possible_delivery(self) -> Self {
        match &self {
            Self::Process(error)
                if process_failure(error) == Some(avcode_events::TurnFailure::SignIn) =>
            {
                Self::PromptUncertainSignIn
            }
            _ => Self::PromptUncertain,
        }
    }

    pub(super) fn classify_startup(self) -> Self {
        if self.is_missing_resume() {
            Self::MissingResume
        } else {
            self
        }
    }

    fn is_missing_resume(&self) -> bool {
        if let Self::PromptNotSent(error) = self {
            return error.is_missing_resume();
        }
        let Self::Process(error) = self else {
            return false;
        };
        let ProcessError::Exit {
            status: Some(status),
            stderr,
        } = error.as_ref()
        else {
            return false;
        };
        !status.success()
            && stderr.text().lines().any(|line| {
                // Zeron verified that the CLI emits this diagnostic and exits.
                line.contains("No conversation found")
            })
    }

    pub(super) fn into_driver_error(self) -> DriverError {
        let failure = match &self {
            Self::Process(error) => process_failure(error),
            Self::SettingsNotApplied(_) => Some(avcode_events::TurnFailure::SettingsNotApplied),
            Self::PromptUncertain | Self::PromptUncertainSignIn => {
                Some(avcode_events::TurnFailure::PromptUncertain)
            }
            _ => None,
        };
        let message = match self {
            Self::Process(error) => process_detail(&error),
            Self::ReaderStopped => "Claude Code's stream reader stopped".into(),
            Self::InitializeTimeout => "Claude Code did not answer initialize (timed out)".into(),
            Self::InitializeRejected => "Claude Code rejected initialization".into(),
            Self::ModeMismatch | Self::ModeNarrower(_) => {
                "Claude Code reported an unexpected permission mode".into()
            }
            Self::SettingsNotApplied(scope) => format!("Claude Code reported that its {scope} did not apply."),
            Self::ModeRejected => "Claude Code rejected the permission mode".into(),
            Self::ModeTimeout => {
                "Claude Code did not acknowledge its permission mode (timed out)".into()
            }
            Self::MissingResume => "Claude Code could not find the previous harness session".into(),
            Self::PromptNotSent(error) => return error.into_driver_error(),
            Self::PromptNotStarted => {
                "Claude Code ended the turn before it started and did not take up the message.".into()
            }
            Self::PromptUncertain => "avcode could not confirm which prompt Claude Code took up. Check the harness session before deciding whether to send another message.".into(),
            Self::PromptUncertainSignIn => "avcode could not confirm which prompt Claude Code took up. Claude Code asked you to sign in. Check the harness session before deciding whether to send another message.".into(),
            Self::TurnFailed(error) => return error,
            Self::Saving(error) => return error,
        };
        DriverError::classified(message, failure)
    }
}

impl From<ProcessError> for Error {
    fn from(error: ProcessError) -> Self {
        Self::Process(Arc::new(error))
    }
}

fn process_failure(error: &ProcessError) -> Option<avcode_events::TurnFailure> {
    match error {
        ProcessError::Exit { stderr, .. }
            if stderr
                .text()
                .lines()
                .any(super::translate::result::signed_out_diagnostic) =>
        {
            Some(avcode_events::TurnFailure::SignIn)
        }
        _ => error.launch_failure(),
    }
}

fn process_detail(error: &ProcessError) -> String {
    match error {
        ProcessError::Launch(reason) => reason.to_string(),
        ProcessError::Spawn(error) => format!("Could not start Claude Code: {error}"),
        ProcessError::MissingPipes => "Could not open Claude Code's standard streams".into(),
        ProcessError::Read(error) => format!("Could not read Claude Code stdout: {error}"),
        ProcessError::Wait(error) => format!("Could not wait for Claude Code: {error}"),
        ProcessError::SetupBudget => {
            "Claude Code exceeded the 32 MiB stdout budget during setup".into()
        }
        ProcessError::LineLimit => "Claude Code stdout line exceeded 1 MiB".into(),
        ProcessError::Exit { stderr, .. }
            if stderr
                .text()
                .lines()
                .any(super::translate::result::signed_out_diagnostic) =>
        {
            "Claude Code is not signed in. Open Claude Code, sign in, then resend your message."
                .into()
        }
        ProcessError::Exit { status, .. } => status.map_or_else(
            || "Claude Code closed stdout before its turn result".into(),
            |status| format!("Claude Code exited before its turn result ({status})"),
        ),
        ProcessError::Encode(error) => format!("Could not encode a Claude Code message: {error}"),
        ProcessError::Write(write) if write.may_have_written => {
            "Claude Code may have received part of a message. avcode closed the connection.".into()
        }
        ProcessError::Write(error) => {
            format!("Could not write to Claude Code stdin: {}", error.source)
        }
        ProcessError::WriteTimeout => "Claude Code did not read stdin (timed out)".into(),
    }
}
