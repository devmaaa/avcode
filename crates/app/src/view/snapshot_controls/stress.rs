//! Observe stress fixtures at the app boundary.

use avcode_events::{Command, ThreadId};

use super::WorkspaceView;

type ReplayTrace = (
    Option<avcode_events::Seq>,
    Option<avcode_events::Seq>,
    usize,
);

thread_local! {
    static STRESS_REPLAY: std::cell::RefCell<Option<Vec<ReplayTrace>>> = const {
        std::cell::RefCell::new(None)
    };
}

impl WorkspaceView {
    pub(crate) fn snapshot_trace_replay() {
        STRESS_REPLAY.with_borrow_mut(|trace| *trace = Some(Vec::new()));
    }

    pub(crate) fn snapshot_take_replay() -> Vec<ReplayTrace> {
        STRESS_REPLAY.with_borrow_mut(|trace| trace.take().unwrap_or_default())
    }

    pub(crate) fn snapshot_record_replay(page: &avcode_events::ThreadLogPage) {
        STRESS_REPLAY.with_borrow_mut(|trace| {
            if let Some(trace) = trace {
                trace.push((
                    page.entries.first().map(|entry| entry.seq),
                    page.entries.last().map(|entry| entry.seq),
                    page.entries.len(),
                ));
            }
        });
    }

    pub(crate) fn snapshot_queue_depths(&self) -> (usize, usize) {
        self.engine.snapshot_queue_depths()
    }

    pub(crate) fn snapshot_send_prompt(&self, thread: ThreadId, text: &str) -> bool {
        self.engine
            .send(Command::SendPrompt {
                thread,
                request: None,
                text: text.into(),
            })
            .is_ok()
    }
}
