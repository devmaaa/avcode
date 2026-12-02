//! The owner's staged Codex experiment, separate from normal engine startup.

mod binary;
mod files;
mod launch;
mod process;
mod session;
mod wire;

use std::fmt;
use std::io;
use std::path::PathBuf;
use std::time::Duration;

use self::files::{Files, Receipt};
use self::launch::Launch;

/// Release of the prepared first-run protocol, independent of the driver's floor.
pub const VERSION: &str = "0.171.0";

/// Explicit paths for the selected native executable and disposable folders.
#[derive(Debug)]
pub struct Diagnostic {
    pub executable: PathBuf,
    pub data_dir: PathBuf,
    pub codex_home: PathBuf,
}

#[derive(Debug, Default)]
pub enum Stage {
    #[default]
    Describe,
    Check,
    Handshake,
    OneTurn(OneTurn),
}

pub struct OneTurn {
    pub prompt: String,
    pub model: String,
    pub reasoning_level: String,
    pub deadline: Duration,
    /// The person reviewed the preceding uncertain receipt and authorizes a new turn.
    pub acknowledge_uncertain: bool,
}

impl fmt::Debug for OneTurn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OneTurn").finish_non_exhaustive()
    }
}

/// The diagnostic reports only locally generated error text.
#[derive(Debug)]
pub struct DiagnosticError(&'static str);

impl fmt::Display for DiagnosticError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for DiagnosticError {}

impl From<io::Error> for DiagnosticError {
    fn from(error: io::Error) -> Self {
        Self(match error.kind() {
            io::ErrorKind::AlreadyExists => {
                "A diagnostic file already exists. Review the saved record."
            }
            io::ErrorKind::NotFound => "A required diagnostic path or record is missing.",
            io::ErrorKind::PermissionDenied => "Permission denied while opening a diagnostic path.",
            _ => "Diagnostic I/O failed.",
        })
    }
}

type Result<T> = std::result::Result<T, DiagnosticError>;

impl Diagnostic {
    /// Returns a safe summary for the app to print. Only named process stages
    /// create a runtime or launch a process.
    pub fn run(&self, stage: Stage) -> Result<String> {
        let launch = Launch::resolve(self)?;
        let mut files = Files::open(&launch, matches!(stage, Stage::Describe))?;
        match stage {
            Stage::Describe => Ok(launch.description()),
            Stage::Check => {
                launch.verify_binary()?;
                files.pass_check()?;
                Ok(format!(
                    "Binary check passed. Native launcher target {:?}; sha256 {}; expected release {VERSION}.",
                    launch.binary.path, launch.binary.sha256
                ))
            }
            Stage::Handshake => {
                files.require_checked()?;
                runtime()?.block_on(session::handshake(&launch, &mut files))?;
                files.pass_handshake()?;
                Ok(format!(
                    "Handshake passed as avcode/{VERSION}. Zero model-start requests."
                ))
            }
            Stage::OneTurn(turn) => {
                turn.validate()?;
                files.require_handshake()?;
                let attempt = files.next_attempt(turn.acknowledge_uncertain)?;
                let result =
                    runtime()?.block_on(session::one_turn(&launch, &mut files, &turn, attempt));
                match (result, files.last_receipt()) {
                    (Ok(answer_bytes), _) => Ok(format!(
                        "One model-start request. Matching admission and completed turn. Answer: {answer_bytes} bytes."
                    )),
                    (Err(_), Some(Receipt::Uncertain)) => Err(DiagnosticError(
                        "Turn admission is uncertain. Inspect the diagnostic trace and reconcile possible work before explicitly authorizing a new prompt.",
                    )),
                    (Err(error), _) => Err(error),
                }
            }
        }
    }
}

impl OneTurn {
    fn validate(&self) -> Result<()> {
        if self.prompt.trim().is_empty() || self.prompt.len() > 4096 {
            return Err(DiagnosticError(
                "Supply one non-empty prompt of at most 4096 bytes.",
            ));
        }
        if !crate::catalogue::valid_id(&self.model)
            || !matches!(
                self.reasoning_level.as_str(),
                "none" | "minimal" | "low" | "medium" | "high" | "xhigh"
            )
        {
            return Err(DiagnosticError(
                "Supply a model and one supported reasoning level.",
            ));
        }
        if !(Duration::from_secs(1)..=Duration::from_secs(60)).contains(&self.deadline) {
            return Err(DiagnosticError(
                "Choose a deadline between 1 and 60 seconds.",
            ));
        }
        Ok(())
    }
}

fn runtime() -> Result<tokio::runtime::Runtime> {
    Ok(tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?)
}
