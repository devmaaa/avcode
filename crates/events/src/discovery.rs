use std::fmt;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::ProbeFailure;

/// The complete result of an engine discovery command or startup run.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DiscoveryResult {
    Disabled,
    Completed {
        harnesses: Vec<HarnessDiscovery>,
    },
    Failed {
        reason: DiscoveryFailure,
    },
    #[serde(other)]
    Unknown,
}

/// Why discovery could not produce a picture of the available harnesses.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiscoveryFailure {
    RelativeHome,
    RelativeProbeDirectory,
    ProbeDirectoryUnavailable,
    WorkerStopped,
    #[serde(other)]
    Unknown,
}

impl fmt::Display for DiscoveryFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::RelativeHome => "Discovery needs an absolute home directory.",
            Self::RelativeProbeDirectory => "Discovery needs an absolute probe directory.",
            Self::ProbeDirectoryUnavailable => {
                "Could not create a temporary directory for discovery."
            }
            Self::WorkerStopped => "Discovery stopped before it finished.",
            Self::Unknown => "Discovery failed for an unknown reason.",
        })
    }
}

/// The coding agent program whose installation was checked.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Harness {
    ClaudeCode,
    Codex,
    Antigravity,
    #[serde(other)]
    Unknown,
}

/// Installations in descending search precedence. An empty list means the
/// harness was not found.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct HarnessDiscovery {
    pub harness: Harness,
    pub installations: Vec<Installation>,
}

impl HarnessDiscovery {
    /// The installation with the highest search precedence, regardless of login state.
    pub fn preferred(&self) -> Option<&Installation> {
        self.installations.first()
    }
}

/// One runnable executable and the results of its probes.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Installation {
    /// The discovered path used to launch the harness. A package-manager shim may depend on it.
    #[serde(with = "crate::wire_path")]
    pub executable: PathBuf,
    /// The canonical path of the discovered executable.
    #[serde(with = "crate::wire_path")]
    pub real_path: PathBuf,
    pub version: VersionState,
    pub login: LoginState,
}

/// The version reported by the executable.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum VersionState {
    Known {
        version: String,
    },
    CouldNotTell {
        reason: ProbeFailure,
    },
    UpdateNeeded {
        version: String,
        minimum: String,
    },
    #[serde(other)]
    Unknown,
}

/// The login mechanism reported by the harness, when known.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoginKind {
    SubscriptionLogin,
    ApiKey,
    #[default]
    Unspecified,
    #[serde(other)]
    Unknown,
}

/// Login as reported by the harness without sending a prompt.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LoginState {
    SignedIn {
        #[serde(default)]
        kind: LoginKind,
    },
    NotSignedIn,
    CouldNotTell {
        reason: ProbeFailure,
    },
    #[serde(other)]
    Unknown,
}
