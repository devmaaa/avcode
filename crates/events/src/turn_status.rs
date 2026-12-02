//! Usage and terminal outcomes reported by a harness.

use serde::{Deserialize, Serialize};

/// Token and limit figures. Each harness reports a different subset, so every
/// figure is optional.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_tokens: Option<u64>,
    /// Total tokens reported by the harness, which can include other categories.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_tokens: Option<u64>,
    /// Tokens currently in the context window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_used: Option<u64>,
    /// Size of the context window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_size: Option<u64>,
}

/// The two usage windows a harness can report without exposing account data.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UsageLimits {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primary: Option<UsageWindow>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secondary: Option<UsageWindow>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UsageWindow {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub used_percent: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_minutes: Option<u64>,
    /// Unix timestamp in milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reset_at_ms: Option<u64>,
}

/// How a thread's last turn ended, as its summary keeps it: why it stopped,
/// and the stop that reached it first when one did.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnEnding {
    pub reason: StopReason,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<crate::StopOrigin>,
}

/// Why a turn stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    /// The harness finished its answer and waits for the person.
    Completed,
    MaxTokens,
    ContextWindowExceeded,
    UsageLimit,
    MaxTurnRequests,
    /// The harness refused to continue.
    Refusal,
    /// The person cancelled the turn.
    Cancelled,
    /// The driver or the harness failed; the turn's detail says how.
    Failed,
    /// The engine closed a turn left unfinished by a crash or quit.
    Interrupted,
    #[serde(other)]
    Unknown,
}

impl StopReason {
    /// Older logs represented the engine's repair as a cancellation with this detail.
    pub fn is_interrupted(self, detail: Option<&str>) -> bool {
        self == Self::Interrupted
            || (self == Self::Cancelled
                && detail == Some("The previous turn was interrupted before it could finish."))
    }
}

/// The cause of a failed turn, when the engine can identify it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnFailure {
    SignIn,
    DiscoveryStale,
    SelectionChanged,
    UpdateNeeded,
    PromptUncertain,
    SettingsNotApplied,
    Provider,
    #[serde(other)]
    Unknown,
}
