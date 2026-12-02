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
    Review {
        description: PermissionDescription,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scope: Option<String>,
        target: Option<Box<PermissionTarget>>,
    },
    #[serde(other)]
    Unknown,
}

/// The driver's account of whether the harness described the action fully.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum PermissionDescription {
    Described {
        tool: String,
    },
    Prepared,
    Undescribed {
        tool: String,
        reason: PermissionIssue,
    },
    #[serde(other)]
    Unknown,
}

/// Why the driver cannot show a complete action.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionIssue {
    MissingCommand,
    MissingFolder,
    MissingFile,
    MissingToolName,
    MissingToolCall,
    MissingInput,
    MissingUrl,
    Invalid,
    #[serde(other)]
    Unsupported,
}

impl PermissionDescription {
    pub fn tool(&self) -> Option<&str> {
        match self {
            Self::Described { tool } | Self::Undescribed { tool, .. } if !tool.is_empty() => {
                Some(tool)
            }
            _ => None,
        }
    }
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

#[cfg(test)]
#[test]
fn legacy_permission_reasons_still_read_as_undescribed() {
    let saved =
        r#"{"status":"undescribed","tool":"Bash","reason":"missing or invalid tool input"}"#;
    assert_eq!(
        serde_json::from_str::<PermissionDescription>(saved).unwrap(),
        PermissionDescription::Undescribed {
            tool: "Bash".into(),
            reason: PermissionIssue::Unsupported,
        }
    );
}
