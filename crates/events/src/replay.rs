use serde::{Deserialize, Serialize};

use crate::{Seq, ThreadLogEntry};

/// Requests entries strictly before `before` and strictly after the
/// command's `after`. By default pages start at the newest end of that range.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplayPage {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<Seq>,
    /// Requested entry count, clamped to the engine's page limit.
    pub limit: u32,
    /// Start at the oldest end of the range and read towards the newest.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub forward: bool,
}

/// An inclusive range of missing sequence numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplayGap {
    pub first: Seq,
    pub last: Seq,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ThreadLogPage {
    /// Entries returned in ascending order.
    pub entries: Vec<ThreadLogEntry>,
    /// Pass back as `before` with the same `after` to get the next older page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub older_before: Option<Seq>,
    /// Start of a turn already open before the first entry, from the saved boundaries.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_started_before: Option<Seq>,
    /// Start of a turn still open at the newest returned entry, from the saved boundaries.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_open_after: Option<Seq>,
    /// Missing ranges in the returned window, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gaps: Vec<ReplayGap>,
}
