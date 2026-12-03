//! A delegated thread's time as every surface shows it: the sidebar's child
//! row, the Recessed Well and the Agents shelf read these, so one child never
//! shows two times. Its title is [`super::agent_title`], its state
//! [`crate::thread::delegation::state`].

use avcode_events::{ThreadActivity, ThreadSummary};

use crate::sidebar_status::Status;

/// How long a delegated thread has worked: from its creation to now while
/// it works or waits, to its last activity once it stopped.
pub(crate) fn elapsed(thread: &ThreadSummary, now: u64) -> u64 {
    span(thread).elapsed(now)
}

/// When a delegated thread started, and when it stopped (`None` while it
/// works or waits): what [`elapsed`] counts, kept without the summary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Span {
    pub(crate) start: u64,
    pub(crate) end: Option<u64>,
}

impl Span {
    pub(crate) fn elapsed(self, now: u64) -> u64 {
        self.end.unwrap_or(now).saturating_sub(self.start)
    }
}

pub(crate) fn span(thread: &ThreadSummary) -> Span {
    let live = matches!(
        Status::of(thread),
        Status::Working | Status::Stopping | Status::Stalled | Status::Waiting
    ) || matches!(thread.activity, ThreadActivity::Running);
    Span {
        start: thread.created_at_ms,
        end: (!live).then_some(thread.updated_at_ms),
    }
}

/// Whether `thread`'s time moves by the second while it is shown.
pub(crate) fn ticking(thread: &ThreadSummary) -> bool {
    thread.delegated_harness.is_some()
        && matches!(
            Status::of(thread),
            Status::Working | Status::Stopping | Status::Stalled | Status::Waiting
        )
}

#[cfg(test)]
mod tests {
    use avcode_events::{DriverSpec, Harness, ThreadId, ThreadInfo};

    use super::*;

    fn agent(activity: ThreadActivity) -> ThreadSummary {
        let mut thread = ThreadSummary::new(
            ThreadInfo {
                id: ThreadId::new("c"),
                parent: Some(ThreadId::new("p")),
                driver: DriverSpec::Codex,
            },
            "Check".into(),
            1_000,
        );
        thread.delegated_harness = Some(Harness::Codex);
        thread.activity = activity;
        thread.updated_at_ms = 49_000;
        thread
    }

    #[test]
    fn a_child_works_until_now_and_stops_at_its_last_activity() {
        let now = 133_000;
        let cases = [
            (ThreadActivity::Running, 132_000, false, true),
            (ThreadActivity::Stalled, 132_000, false, true),
            (ThreadActivity::WaitingForPermission, 132_000, false, true),
            (ThreadActivity::Idle, 48_000, true, false),
            (ThreadActivity::Failed, 48_000, false, false),
            (ThreadActivity::Interrupted, 48_000, false, false),
        ];
        for (activity, time, _, moves) in cases {
            let thread = agent(activity);
            assert_eq!(elapsed(&thread, now), time, "{activity:?}");
            assert_eq!(ticking(&thread), moves, "{activity:?}");
        }
    }

    #[test]
    fn a_thread_the_person_started_never_ticks() {
        let mut thread = agent(ThreadActivity::Running);
        thread.delegated_harness = None;
        assert!(!ticking(&thread));
    }
}
