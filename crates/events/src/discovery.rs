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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        warning: Option<String>,
    },
    Failed {
        reason: DiscoveryFailure,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        harnesses: Vec<HarnessDiscovery>,
    },
    #[serde(other)]
    Unknown,
}

/// Why discovery could not produce a picture of the available harnesses.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiscoveryFailure {
    MissingHome,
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
            Self::MissingHome => "Discovery couldn’t find the HOME directory.",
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
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Harness {
    ClaudeCode,
    Codex,
    Antigravity,
    #[default]
    #[serde(other)]
    Unknown,
}

impl Harness {
    pub const KNOWN: [Self; 3] = [Self::ClaudeCode, Self::Codex, Self::Antigravity];

    pub fn index(self) -> Option<usize> {
        Self::KNOWN.iter().position(|kind| *kind == self)
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude",
            Self::Codex => "codex",
            Self::Antigravity => "antigravity",
            Self::Unknown => "unknown",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::KNOWN.into_iter().find(|harness| harness.key() == key)
    }
}

/// The harnesses an entry point permits discovery to probe.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct HarnessSet([bool; 3]);

impl HarnessSet {
    pub const NONE: Self = Self([false; 3]);
    pub const ALL: Self = Self([true; 3]);
    pub const CODEX_ONLY: Self = Self([false, true, false]);

    pub fn insert(&mut self, harness: Harness) {
        if let Some(index) = harness.index() {
            self.0[index] = true;
        }
    }

    pub fn contains(self, harness: Harness) -> bool {
        harness.index().is_some_and(|index| self.0[index])
    }

    pub fn is_empty(self) -> bool {
        self == Self::NONE
    }
}

/// The published outcome of admission. Probe details remain separate facts.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Readiness {
    Ready,
    SignedOut,
    UpdateNeeded {
        reason: String,
    },
    NotInstalled,
    CouldNotCheck {
        reason: String,
    },
    NotChecked,
    #[default]
    #[serde(other)]
    Unknown,
}

impl Readiness {
    pub fn ready(&self) -> bool {
        matches!(self, Self::Ready)
    }

    fn is_unknown(&self) -> bool {
        matches!(self, Self::Unknown)
    }
}

/// Installations in search order and the engine's selected entry.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct HarnessDiscovery {
    pub harness: Harness,
    pub installations: Vec<Installation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected: Option<usize>,
    #[serde(default, skip_serializing_if = "Readiness::is_unknown")]
    pub without_installation: Readiness,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minimum_release: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "crate::wire_path::optional"
    )]
    pub cleared_pin: Option<PathBuf>,
}

impl HarnessDiscovery {
    /// The installation chosen by admission, or the first for a legacy report.
    pub fn preferred(&self) -> Option<&Installation> {
        self.selected
            .or_else(|| self.without_installation.is_unknown().then_some(0))
            .and_then(|index| self.installations.get(index))
    }

    pub fn readiness(&self) -> &Readiness {
        self.preferred()
            .map_or(&self.without_installation, |installation| {
                &installation.readiness
            })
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
    #[serde(default, skip_serializing_if = "Readiness::is_unknown")]
    pub readiness: Readiness,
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

impl VersionState {
    pub fn release(&self) -> Option<&str> {
        match self {
            Self::Known { version } | Self::UpdateNeeded { version, .. } => Some(version),
            _ => None,
        }
    }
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
