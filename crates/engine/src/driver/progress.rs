//! A live turn can stay open while the harness is quiet.

use std::time::Duration;

use avcode_events::ThreadEvent;
use tokio::time::Instant;

use super::Turn;

const QUIET: Duration = Duration::from_secs(90);

#[derive(Debug)]
pub(crate) struct Progress {
    deadline: Instant,
    waiting: bool,
    stalled: bool,
}

impl Progress {
    pub(crate) fn new() -> Self {
        Self {
            deadline: Instant::now() + QUIET,
            waiting: false,
            stalled: false,
        }
    }

    pub(crate) fn received(&mut self, turn: &Turn) {
        self.deadline = turn.silence_now() + QUIET;
        if std::mem::replace(&mut self.stalled, false) {
            turn.emit(ThreadEvent::TurnProgress { stalled: false });
        }
    }

    pub(crate) fn deadline(&mut self, turn: &Turn, waiting: bool) -> Option<Instant> {
        if self.waiting != waiting {
            self.waiting = waiting;
            self.received(turn);
        }
        (!self.waiting && !self.stalled).then_some(self.deadline)
    }

    pub(crate) fn stalled(&mut self, turn: &Turn) {
        self.stalled = true;
        turn.emit(ThreadEvent::TurnProgress { stalled: true });
    }
}

pub(crate) async fn until(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::TurnOutput;
    use avcode_events::PermissionMode;
    use tokio::sync::{mpsc, watch};

    #[tokio::test(start_paused = true)]
    async fn silence_waits_for_the_person_then_stalls_once_and_clears_on_work() {
        let (output, mut events) = mpsc::unbounded_channel();
        let (_cancel, cancel) = watch::channel(false);
        let (_mode, mode) = watch::channel(PermissionMode::Ask);
        let turn = Turn::new(output, cancel, mode);
        let mut progress = Progress::new();

        assert!(progress.deadline(&turn, true).is_none());
        tokio::time::advance(QUIET * 2).await;
        assert!(events.try_recv().is_err());
        let deadline = progress.deadline(&turn, false);
        assert_eq!(deadline, Some(Instant::now() + QUIET));
        until(deadline).await;
        progress.stalled(&turn);
        assert!(matches!(
            events.try_recv(),
            Ok(TurnOutput::Event(ThreadEvent::TurnProgress {
                stalled: true
            }))
        ));
        assert!(progress.deadline(&turn, false).is_none());
        progress.received(&turn);
        assert!(matches!(
            events.try_recv(),
            Ok(TurnOutput::Event(ThreadEvent::TurnProgress {
                stalled: false
            }))
        ));
        assert!(progress.deadline(&turn, false).is_some());
    }
}
