//! The permission mode in the thread log and the words used to show it.

use avcode_events::{PermissionMode, PermissionModeCause};

use crate::thread::Thread;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ModeChange {
    pub(crate) requested: PermissionMode,
    pub(crate) effective: PermissionMode,
    pub(crate) cause: PermissionModeCause,
}

impl Default for ModeChange {
    fn default() -> Self {
        Self {
            requested: PermissionMode::Ask,
            effective: PermissionMode::Ask,
            cause: PermissionModeCause::Unknown,
        }
    }
}

impl ModeChange {
    pub(crate) fn line(self) -> String {
        let actor = match self.cause {
            PermissionModeCause::Person => "you chose",
            PermissionModeCause::Harness => "harness asked for a change",
            PermissionModeCause::Parent => "limited by the parent thread",
            PermissionModeCause::Unknown => "changed",
        };
        let effective = label(self.effective);
        if displayed(self.requested) == displayed(self.effective) {
            format!("Permission mode: {effective} · {actor}")
        } else {
            let requested = label(self.requested);
            match self.cause {
                PermissionModeCause::Person => {
                    format!("Permission mode: {effective} · you chose {requested}")
                }
                PermissionModeCause::Harness => {
                    format!("Permission mode: {effective} · harness asked for {requested}")
                }
                _ => format!("Permission mode: {effective} · {actor} · {requested} requested"),
            }
        }
    }

    pub(crate) fn explanation(self) -> Option<String> {
        (displayed(self.effective) < displayed(self.requested)).then(|| {
            let requested = label(self.requested);
            let effective = label(self.effective);
            match self.cause {
                PermissionModeCause::Harness => {
                    format!(
                        "The harness asked for {requested}. This thread only allows {effective}."
                    )
                }
                PermissionModeCause::Parent => {
                    format!(
                        "The parent thread now allows only {effective}. {requested} was requested."
                    )
                }
                PermissionModeCause::Person | PermissionModeCause::Unknown => {
                    format!("Using {effective} instead of {requested}.")
                }
            }
        })
    }
}

pub(crate) fn label(mode: PermissionMode) -> &'static str {
    match mode {
        PermissionMode::ReadOnly | PermissionMode::Unknown => "Read only",
        PermissionMode::Ask => "Ask",
        PermissionMode::AcceptEdits => "Accept edits",
        PermissionMode::AutoReview => "Auto review",
        PermissionMode::FullAccess => "Full access",
    }
}

pub(crate) fn meaning(mode: PermissionMode) -> &'static str {
    match mode {
        PermissionMode::ReadOnly | PermissionMode::Unknown => {
            "Reads and searches. Changes and commands that could make changes are refused."
        }
        PermissionMode::Ask => "Reads run. Every edit and command asks first.",
        PermissionMode::AcceptEdits => {
            "Edits in this folder run. Commands and anything outside it ask."
        }
        PermissionMode::AutoReview => {
            "The harness approves routine actions and asks about the rest."
        }
        PermissionMode::FullAccess => {
            "Runs without asking, unless a rule you or the harness set stops it."
        }
    }
}

pub(crate) fn displayed(mode: PermissionMode) -> PermissionMode {
    mode.max(PermissionMode::ReadOnly)
}

pub(crate) fn child_limit(
    parent: Option<&Thread>,
    listed: Option<PermissionMode>,
) -> PermissionMode {
    let applied = parent
        .filter(|copy| copy.last_seq().is_some())
        .map(|copy| copy.mode().effective);
    displayed(applied.or(listed).unwrap_or(PermissionMode::ReadOnly))
}

pub(crate) fn choices(limit: PermissionMode) -> impl Iterator<Item = PermissionMode> {
    PermissionMode::ALL
        .into_iter()
        .filter(move |&mode| mode <= displayed(limit))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_lines_and_explanations_use_the_recorded_cause() {
        use PermissionMode::{Ask, FullAccess};
        use PermissionModeCause::{Harness, Parent, Person, Unknown};

        for (cause, line, explanation) in [
            (
                Person,
                "Permission mode: Ask · you chose Full access",
                "Using Ask instead of Full access.",
            ),
            (
                Harness,
                "Permission mode: Ask · harness asked for Full access",
                "The harness asked for Full access. This thread only allows Ask.",
            ),
            (
                Parent,
                "Permission mode: Ask · limited by the parent thread · Full access requested",
                "The parent thread now allows only Ask. Full access was requested.",
            ),
            (
                Unknown,
                "Permission mode: Ask · changed · Full access requested",
                "Using Ask instead of Full access.",
            ),
        ] {
            let change = ModeChange {
                requested: FullAccess,
                effective: Ask,
                cause,
            };
            assert_eq!(change.line(), line);
            assert_eq!(change.explanation().as_deref(), Some(explanation));
        }
    }

    #[test]
    fn an_unrecognized_effective_mode_is_read_only() {
        use PermissionMode::{Ask, ReadOnly, Unknown};
        assert_eq!(label(Unknown), "Read only");
        assert_eq!(meaning(Unknown), meaning(ReadOnly));
        let mode = ModeChange {
            requested: Ask,
            effective: Unknown,
            cause: PermissionModeCause::Unknown,
        };
        assert_eq!(
            mode.explanation().as_deref(),
            Some("Using Read only instead of Ask.")
        );
    }

    #[test]
    fn a_fresh_parent_uses_the_summary_or_read_only_until_an_entry_arrives() {
        use avcode_events::{Seq, ThreadEvent, ThreadId, ThreadLogEntry};

        let mut parent = Thread::new(ThreadId::new("parent"));
        assert_eq!(child_limit(Some(&parent), None), PermissionMode::ReadOnly);
        assert_eq!(
            child_limit(Some(&parent), Some(PermissionMode::AcceptEdits)),
            PermissionMode::AcceptEdits
        );
        parent.apply(&ThreadLogEntry {
            seq: Seq::FIRST,
            time_ms: 0,
            event: ThreadEvent::PermissionModeChanged {
                requested: PermissionMode::FullAccess,
                effective: PermissionMode::Unknown,
                cause: PermissionModeCause::Unknown,
            },
        });
        assert_eq!(
            child_limit(Some(&parent), Some(PermissionMode::FullAccess)),
            PermissionMode::ReadOnly
        );
        assert_eq!(
            choices(PermissionMode::Unknown).collect::<Vec<_>>(),
            [PermissionMode::ReadOnly]
        );
    }
}
