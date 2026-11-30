//! Permission modes: how much a thread may do without asking (ADR 0008).

use std::cmp::Ordering;

use serde::{Deserialize, Serialize};

/// How much a thread may do without asking the person.
///
/// The modes are ordered by reach, narrowest first, and compare that way:
/// `PermissionMode::Ask < PermissionMode::FullAccess`. The labels mean the
/// same on every harness; each driver maps them to its harness's settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionMode {
    /// Reads and searches. Every change is refused without asking.
    ReadOnly,
    /// Reads run. Every edit and every command asks first.
    #[default]
    Ask,
    /// Edits inside the thread's folder run. Commands, and anything outside
    /// the folder, ask.
    AcceptEdits,
    /// The harness's own reviewer approves routine actions and asks about
    /// the rest.
    AutoReview,
    /// Everything runs without asking, except what a rule of the person's or
    /// the harness's still stops.
    FullAccess,
    /// A mode written by a newer avcode. It compares narrower than every
    /// known mode, and the engine runs it as [`PermissionMode::ReadOnly`].
    #[serde(other)]
    Unknown,
}

impl PermissionMode {
    /// The five modes a person can choose, narrowest first.
    pub const ALL: [PermissionMode; 5] = [
        PermissionMode::ReadOnly,
        PermissionMode::Ask,
        PermissionMode::AcceptEdits,
        PermissionMode::AutoReview,
        PermissionMode::FullAccess,
    ];

    fn reach(self) -> u8 {
        match self {
            PermissionMode::Unknown => 0,
            PermissionMode::ReadOnly => 1,
            PermissionMode::Ask => 2,
            PermissionMode::AcceptEdits => 3,
            PermissionMode::AutoReview => 4,
            PermissionMode::FullAccess => 5,
        }
    }
}

impl Ord for PermissionMode {
    fn cmp(&self, other: &Self) -> Ordering {
        self.reach().cmp(&other.reach())
    }
}

impl PartialOrd for PermissionMode {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Who caused a change of a thread's permission mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionModeCause {
    /// The person chose the mode, when starting the thread or later.
    Person,
    /// The harness proposed or announced the change by itself.
    Harness,
    /// An ancestor thread's narrower mode limited this thread.
    Parent,
    #[serde(other)]
    Unknown,
}

/// Who answered a permission request.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionResolver {
    /// The person answered, or nobody did before the turn ended.
    #[default]
    Person,
    /// The engine answered because of the thread's permission mode.
    Mode,
    /// The engine answered because the person had allowed this tool or
    /// command for the rest of the thread.
    Grant,
    #[serde(other)]
    Unknown,
}

impl PermissionResolver {
    pub(crate) fn is_person(&self) -> bool {
        *self == PermissionResolver::Person
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_compare_by_reach() {
        let mut sorted = PermissionMode::ALL;
        sorted.reverse();
        sorted.sort();
        assert_eq!(sorted, PermissionMode::ALL);
        assert!(PermissionMode::Unknown < PermissionMode::ReadOnly);
        assert_eq!(
            PermissionMode::FullAccess.min(PermissionMode::AcceptEdits),
            PermissionMode::AcceptEdits
        );
    }

    #[test]
    fn a_new_thread_starts_in_ask() {
        assert_eq!(PermissionMode::default(), PermissionMode::Ask);
    }
}
