//! A permission request's offered choices, its target and its answer.

use serde::{Deserialize, Serialize};

use crate::ids::{PermissionOptionId, ToolCallId};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PermissionTarget {
    CommandLine {
        command: String,
    },
    Path {
        path: String,
    },
    Diff {
        tool_call: ToolCallId,
    },
    NetworkHost {
        host: String,
    },
    #[serde(other)]
    Unknown,
}

/// One choice offered by a permission request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionOption {
    pub id: PermissionOptionId,
    /// The label the harness gives the option.
    pub label: String,
    pub kind: PermissionOptionKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionOptionKind {
    AllowOnce,
    AllowAlways,
    RejectOnce,
    RejectAlways,
    #[serde(other)]
    Unknown,
}

/// The answer to a permission request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum PermissionOutcome {
    /// The person chose one of the offered options.
    Selected { option: PermissionOptionId },
    /// No choice was made: the turn was cancelled or ended first. A driver
    /// treats this as a rejection.
    Cancelled,
    /// An outcome written by a newer avcode; read as [`PermissionOutcome::Cancelled`].
    #[serde(other)]
    Unknown,
}
