//! Polls owned output, decisions, and prompt ownership while the turn is live.

use super::{Duration, Error, Exchange, StopReason, next_output};

impl Exchange<'_> {
    pub(super) async fn read_live(&mut self) -> Result<StopReason, Error> {
        self.progress.received(self.turn);
        let mut activity = self.connection.activity();
        let mut ownership = crate::driver::reply_wait::ReplyWait::new(
            Some(self.turn),
            Duration::from_secs(90),
            "Claude Code to confirm the prompt",
        );
        loop {
            if let Some(end) = self.end_after_mode.take() {
                return end;
            }
            let quiet_at = self.progress.deadline(
                self.turn,
                !self.permissions.is_empty() || !self.questions.is_empty(),
            );
            tokio::select! {
                biased;
                Ok(()) = self.updates.changed() => self.sync_mode(false).await?,
                result = self.writes.ended() => {
                    result.map_err(Error::from)?;
                    return Err(Error::ReaderStopped);
                }
                Some(Ok((request, outcome))) = self.replies.join_next() => {
                    self.answer_permission(&request, &outcome)?;
                }
                (id, reply, outcome) = self.questions.next() => {
                    self.reply_to_question(&id, reply, outcome)?;
                }
                frame = next_output(self.turn, &mut self.queued, &mut self.route.frames) => {
                    if !self.started && frame.is_some() {
                        ownership.received(Some(self.turn));
                    }
                    if let Some(reason) = self.read_frame(frame).await? {
                        return Ok(reason);
                    }
                }
                Ok(()) = activity.changed(), if !self.started => ownership.received(Some(self.turn)),
                () = ownership.expires(Some(self.turn)), if !self.started => {
                    return Err(Error::PromptUncertain);
                }
                () = self.turn.silence_until(quiet_at) => self.progress.stalled(self.turn),
            }
            tokio::task::yield_now().await;
        }
    }
}
