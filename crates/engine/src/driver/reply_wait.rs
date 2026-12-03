//! A harness reply has a silence window and one notice for a prolonged wait.

use std::time::Duration;

use avcode_events::ThreadEvent;
use tokio::time::Instant;

use super::Turn;

const NOTICE_AFTER: Duration = Duration::from_secs(30);

pub(crate) struct ReplyWait {
    quiet: Duration,
    deadline: Instant,
    notice: Option<Instant>,
    reply: &'static str,
}

impl ReplyWait {
    pub(crate) fn new(turn: Option<&Turn>, quiet: Duration, reply: &'static str) -> Self {
        Self {
            quiet,
            deadline: now(turn) + quiet,
            notice: turn.map(|_| Instant::now() + NOTICE_AFTER),
            reply,
        }
    }

    pub(crate) fn received(&mut self, turn: Option<&Turn>) {
        self.deadline = now(turn) + self.quiet;
        if self.notice.is_some_and(|at| Instant::now() >= at) {
            self.mention(turn);
        }
    }

    pub(crate) async fn expires(&mut self, turn: Option<&Turn>) {
        loop {
            tokio::select! {
                biased;
                () = expires_at(turn, self.deadline) => return,
                () = super::progress::until(self.notice) => self.mention(turn),
            }
        }
    }

    fn mention(&mut self, turn: Option<&Turn>) {
        self.notice = None;
        if let Some(turn) = turn {
            mention(turn, self.reply);
        }
    }
}

pub(crate) async fn with_notice<T>(
    turn: &Turn,
    reply: &'static str,
    wait: impl Future<Output = T>,
) -> T {
    tokio::pin!(wait);
    tokio::select! {
        biased;
        result = &mut wait => result,
        () = tokio::time::sleep(NOTICE_AFTER) => {
            mention(turn, reply);
            wait.await
        }
    }
}

fn mention(turn: &Turn, reply: &str) {
    turn.emit(ThreadEvent::EngineNotice {
        text: format!("avcode is still waiting for {reply}."),
    });
}

pub(crate) async fn expires(wait: Option<&mut ReplyWait>, turn: &Turn) {
    if let Some(wait) = wait {
        wait.expires(Some(turn)).await;
    } else {
        std::future::pending::<()>().await;
    }
}

fn now(turn: Option<&Turn>) -> Instant {
    turn.map_or_else(Instant::now, Turn::silence_now)
}

async fn expires_at(turn: Option<&Turn>, at: Instant) {
    if let Some(turn) = turn {
        turn.silence_until(Some(at)).await;
    } else {
        tokio::time::sleep_until(at).await;
    }
}

#[cfg(test)]
mod tests {
    use avcode_events::PermissionMode;
    use tokio::sync::{mpsc, watch};

    use super::*;
    use crate::driver::TurnOutput;

    #[tokio::test(start_paused = true)]
    async fn continuous_frames_restart_each_window_and_announce_waiting_once() {
        let (output, mut events) = mpsc::unbounded_channel();
        let (_stop, stop) = watch::channel(false);
        let (_mode, mode) = watch::channel(PermissionMode::Ask);
        let turn = Turn::new(output, stop, mode);
        let mut wait = ReplyWait::new(Some(&turn), Duration::from_secs(5), "a mode reply");
        for _ in 0..10 {
            assert!(
                tokio::time::timeout(Duration::from_secs(4), wait.expires(Some(&turn)))
                    .await
                    .is_err()
            );
            wait.received(Some(&turn));
        }
        assert!(matches!(
            events.try_recv(),
            Ok(TurnOutput::Event(ThreadEvent::EngineNotice { text }))
            if text == "avcode is still waiting for a mode reply."
        ));
        assert!(events.try_recv().is_err());
        let last = Instant::now();
        wait.expires(Some(&turn)).await;
        assert_eq!(last.elapsed(), Duration::from_secs(5));
    }
}
