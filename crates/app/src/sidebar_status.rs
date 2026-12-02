//! Status priority and rollup across the rows hidden inside a working folder.

use avcode_events::{ThreadActivity, ThreadSummary};

use crate::theme::tokens::StateKind;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Status {
    #[default]
    Idle,
    Unread,
    Working,
    /// Running, and a stop was requested for the turn.
    Stopping,
    /// Running, with no word from the harness for a while.
    Stalled,
    Interrupted,
    Failed,
    Waiting,
}

impl Status {
    pub(crate) fn of(thread: &ThreadSummary) -> Self {
        // The summary keeps the fact only while the turn runs. A stop
        // cancels its turn's decisions and the engine answers none while it
        // stops, so one still listed cannot be answered: Stopping wins.
        if thread.stop_requested {
            return Self::Stopping;
        }
        if !thread.pending_permissions.is_empty() || !thread.pending_questions.is_empty() {
            return Self::Waiting;
        }
        match thread.activity {
            ThreadActivity::WaitingForPermission | ThreadActivity::WaitingForQuestion => {
                Self::Waiting
            }
            ThreadActivity::Failed => Self::Failed,
            ThreadActivity::Interrupted => Self::Interrupted,
            ThreadActivity::Running => Self::Working,
            ThreadActivity::Stalled => Self::Stalled,
            _ if thread.unread => Self::Unread,
            _ => Self::Idle,
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Idle => "Idle",
            Self::Unread => "Unread",
            Self::Working => "Working",
            Self::Stopping => "Stopping",
            Self::Stalled => "Stalled",
            Self::Interrupted => "Interrupted",
            Self::Failed => "Failed",
            Self::Waiting => "Needs you",
        }
    }

    /// The Lucide icon drawn in a row's mark slot. Unread draws a dot
    /// instead and Idle draws nothing.
    pub(crate) fn icon(self) -> Option<&'static str> {
        match self {
            Self::Idle | Self::Unread => None,
            Self::Working | Self::Stopping => Some("icons/loader-circle.svg"),
            Self::Stalled => Some("icons/circle-alert.svg"),
            Self::Interrupted => Some("icons/circle-pause.svg"),
            Self::Failed => Some("icons/circle-x.svg"),
            Self::Waiting => Some("icons/circle-alert.svg"),
        }
    }

    /// The state tone the mark takes its colour from.
    pub(crate) fn state(self) -> StateKind {
        match self {
            Self::Working | Self::Stopping => StateKind::Working,
            Self::Waiting | Self::Interrupted | Self::Stalled => StateKind::Attention,
            Self::Failed => StateKind::Failure,
            Self::Idle | Self::Unread => StateKind::Neutral,
        }
    }
}

/// Decisions in `thread` the person can still answer: none while it stops.
pub(crate) fn waiting_count(thread: &ThreadSummary) -> usize {
    if thread.stop_requested {
        return 0;
    }
    (thread.pending_permissions.len() + thread.pending_questions.len())
        .max(usize::from(Status::of(thread) == Status::Waiting))
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Rollup {
    pub(crate) urgent: Status,
    pub(crate) threads: usize,
    pub(crate) waiting: usize,
    pub(crate) unread: usize,
    pub(crate) working: usize,
    pub(crate) stalled: usize,
    pub(crate) failed: usize,
    pub(crate) interrupted: usize,
}

impl Rollup {
    pub(crate) fn from_threads<'a>(threads: impl Iterator<Item = &'a ThreadSummary>) -> Self {
        let mut totals = Self::default();
        for thread in threads {
            let status = Status::of(thread);
            totals.urgent = totals.urgent.max(status);
            totals.threads += 1;
            totals.waiting += waiting_count(thread);
            totals.unread += usize::from(thread.unread);
            totals.working += usize::from(matches!(status, Status::Working | Status::Stopping));
            totals.stalled += usize::from(status == Status::Stalled);
            totals.failed += usize::from(status == Status::Failed);
            totals.interrupted += usize::from(status == Status::Interrupted);
        }
        totals
    }

    pub(crate) fn description(&self) -> String {
        let threads = if self.threads == 1 {
            "thread"
        } else {
            "threads"
        };
        let mut parts = vec![format!(
            "{} {threads}",
            crate::thread_index::count(self.threads)
        )];
        for (count, label) in [
            (self.waiting, "waiting"),
            (self.failed, "failed"),
            (self.interrupted, "interrupted"),
            (self.stalled, "stalled"),
            (self.working, "working"),
            (self.unread, "unread"),
        ] {
            if count > 0 {
                parts.push(format!("{} {label}", crate::thread_index::count(count)));
            }
        }
        parts.join(" · ")
    }
}

#[cfg(test)]
mod tests {
    use avcode_events::{DriverSpec, ThreadId, ThreadInfo};

    use super::*;

    #[test]
    fn urgent_state_and_counts_are_independent() {
        let make_thread = |activity, unread| {
            let mut thread = ThreadSummary::new(
                ThreadInfo {
                    id: ThreadId::new("test"),
                    parent: None,
                    driver: DriverSpec::Codex,
                },
                "Review".into(),
                0,
            );
            thread.activity = activity;
            thread.unread = unread;
            thread
        };
        let threads = [
            make_thread(ThreadActivity::Running, true),
            make_thread(ThreadActivity::Interrupted, false),
            make_thread(ThreadActivity::Failed, true),
            make_thread(ThreadActivity::WaitingForPermission, false),
            make_thread(ThreadActivity::Stalled, false),
        ];
        assert_eq!(
            Rollup::from_threads(threads.iter()),
            Rollup {
                urgent: Status::Waiting,
                threads: 5,
                waiting: 1,
                unread: 2,
                working: 1,
                stalled: 1,
                failed: 1,
                interrupted: 1,
            }
        );
        assert_eq!(Status::of(&threads[4]), Status::Stalled);
        assert_eq!(Status::Stalled.label(), "Stalled");
    }

    /// A stop cancels every decision of its turn and the engine answers
    /// none of them while it stops: a decision still in the summary cannot
    /// be answered, so the turn reads Stopping and nothing counts as
    /// waiting. Without the stop the decision wins: it needs the person.
    #[test]
    fn a_stop_outranks_decisions_it_made_unanswerable() {
        let mut thread = ThreadSummary::new(
            ThreadInfo {
                id: ThreadId::new("test"),
                parent: None,
                driver: DriverSpec::Codex,
            },
            "Review".into(),
            0,
        );
        thread.activity = ThreadActivity::WaitingForPermission;
        thread
            .pending_permissions
            .push(avcode_events::PendingPermissionSummary {
                id: avcode_events::PermissionId::new("p1"),
                tool_call: avcode_events::ToolCallId::new("t1"),
                title: "Edit".into(),
                seq: avcode_events::Seq(2),
                subagent: None,
                options: Vec::new(),
            });
        assert_eq!(Status::of(&thread), Status::Waiting);
        assert_eq!(waiting_count(&thread), 1);
        thread.stop_requested = true;
        assert_eq!(Status::of(&thread), Status::Stopping);
        assert_eq!(waiting_count(&thread), 0);
        let rollup = Rollup::from_threads(std::iter::once(&thread));
        assert_eq!((rollup.urgent, rollup.waiting), (Status::Stopping, 0));
    }

    #[test]
    fn every_status_but_idle_has_a_mark_and_a_tone_beyond_neutral_when_urgent() {
        for status in [
            Status::Working,
            Status::Stalled,
            Status::Interrupted,
            Status::Failed,
            Status::Waiting,
        ] {
            assert!(status.icon().is_some(), "{status:?} has no icon");
            assert_ne!(status.state(), StateKind::Neutral, "{status:?}");
        }
        assert_eq!(Status::Idle.icon(), None);
        assert_eq!(Status::Unread.icon(), None);
        assert_eq!(Status::Failed.state(), StateKind::Failure);
    }
}
