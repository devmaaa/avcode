use std::{fmt, io};

use serde::{Deserialize, Serialize};

/// A probe failure without raw harness output, which can contain login details.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ProbeFailure {
    VersionUnavailable,
    Spawn {
        kind: ProbeIoKind,
    },
    Io {
        kind: ProbeIoKind,
    },
    TimedOut,
    OutputLimit,
    /// `None` means the process was terminated by a signal.
    UnexpectedExit {
        code: Option<i32>,
    },
    UnrecognizedOutput,
    UnsupportedProtocolVersion {
        version: u32,
    },
    /// The harness refused the request. Only its numeric code is retained.
    ProtocolError {
        code: i64,
    },
    Cleanup {
        kind: ProbeIoKind,
    },
    #[serde(other)]
    Unknown,
}

impl fmt::Display for ProbeFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::VersionUnavailable => {
                formatter.write_str("Could not determine the harness version.")
            }
            Self::Spawn { kind } => write!(formatter, "Could not start the harness ({kind})."),
            Self::Io { kind } => write!(
                formatter,
                "Could not communicate with the harness ({kind})."
            ),
            Self::TimedOut => formatter.write_str("The harness took too long to respond."),
            Self::OutputLimit => formatter.write_str("The harness sent too much output."),
            Self::UnexpectedExit { code: Some(code) } => {
                write!(
                    formatter,
                    "The harness exited unexpectedly with status {code}."
                )
            }
            Self::UnexpectedExit { code: None } => {
                formatter.write_str("The harness was terminated.")
            }
            Self::UnrecognizedOutput => {
                formatter.write_str("The harness gave an unrecognized response.")
            }
            Self::UnsupportedProtocolVersion { version } => {
                write!(
                    formatter,
                    "The harness uses unsupported protocol version {version}."
                )
            }
            Self::ProtocolError { code } => {
                write!(formatter, "The harness refused the check (error {code}).")
            }
            Self::Cleanup { kind } => write!(
                formatter,
                "Could not stop the harness after the check ({kind})."
            ),
            Self::Unknown => formatter.write_str("The harness check failed for an unknown reason."),
        }
    }
}

impl From<io::Error> for ProbeFailure {
    fn from(error: io::Error) -> Self {
        Self::Io {
            kind: error.kind().into(),
        }
    }
}

/// Stable I/O categories for probe failures. Raw operating system errors are omitted.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProbeIoKind {
    NotFound,
    PermissionDenied,
    InvalidInput,
    InvalidData,
    BrokenPipe,
    TimedOut,
    Other,
    #[serde(other)]
    Unknown,
}

impl From<io::ErrorKind> for ProbeIoKind {
    fn from(kind: io::ErrorKind) -> Self {
        match kind {
            io::ErrorKind::NotFound => Self::NotFound,
            io::ErrorKind::PermissionDenied => Self::PermissionDenied,
            io::ErrorKind::InvalidInput => Self::InvalidInput,
            io::ErrorKind::InvalidData => Self::InvalidData,
            io::ErrorKind::BrokenPipe => Self::BrokenPipe,
            io::ErrorKind::TimedOut => Self::TimedOut,
            _ => Self::Other,
        }
    }
}

impl fmt::Display for ProbeIoKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::NotFound => "file not found",
            Self::PermissionDenied => "permission denied",
            Self::InvalidInput => "invalid input",
            Self::InvalidData => "invalid data",
            Self::BrokenPipe => "the connection closed",
            Self::TimedOut => "timed out",
            Self::Other | Self::Unknown => "I/O error",
        })
    }
}
