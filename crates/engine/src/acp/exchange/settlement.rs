//! Settles control replies and decisions at the prompt boundary.

use std::time::Duration;

use avcode_events::StopReason;
use tokio::time::{Instant, timeout, timeout_at};

use super::{Connection, Error, Exchange, Inbox, protocol};

impl Exchange<'_> {
    pub(super) async fn finish_prompt(
        &mut self,
        connection: &mut Connection,
        inbox: &mut Inbox,
        reason: StopReason,
        grace: Duration,
    ) -> Result<StopReason, Error> {
        let turn = self.turn;
        let cancelled_at = self.cancel_at;
        let settle = async {
            self.close_requests().await?;
            self.settle_mode(connection, inbox).await
        };
        tokio::pin!(settle);
        if let Some(at) = cancelled_at {
            timeout_at(at, &mut settle)
                .await
                .map_err(|_| Error::CancelTimeout)??;
        } else {
            tokio::select! {
                result = &mut settle => result?,
                () = turn.cancelled() => {
                    timeout(grace, &mut settle).await.map_err(|_| Error::CancelTimeout)??;
                }
            }
        }
        Ok(reason)
    }

    async fn settle_mode(
        &mut self,
        connection: &mut Connection,
        inbox: &mut Inbox,
    ) -> Result<(), Error> {
        while let Some((_, wait)) = &mut self.mode_request {
            let message = tokio::select! {
                biased;
                reply = self.permissions.answer(), if !self.permissions.is_empty() => {
                    self.permission_answer(reply)?;
                    continue;
                }
                (id, reply, outcome) = self.questions.next() => {
                    self.send_question(&id, reply, outcome)?;
                    continue;
                }
                result = self.writes.ended() => {
                    result.map_err(Error::from)?;
                    return Err(Error::ReaderStopped);
                }
                message = inbox.receive_output(connection, self.turn) => message?,
                () = wait.expires(Some(self.turn)) => return Err(Error::TimedOut("permission mode")),
            };
            wait.received(Some(self.turn));
            self.message(connection, inbox, None, &message).await?;
        }
        Ok(())
    }

    pub(super) async fn cancel(&mut self, grace: Duration) -> Result<(), Error> {
        self.turn.allow_stop_output();
        let deadline = Instant::now() + grace;
        self.cancel_at = Some(deadline);
        timeout_at(deadline, async {
            self.writes.send(protocol::cancel(self.session))?;
            self.close_requests().await
        })
        .await
        .map_err(|_| Error::CancelTimeout)?
    }

    pub(in crate::acp) async fn finish_writes(&mut self) -> Result<(), Error> {
        self.writes.finish().await.map_err(Error::from)
    }

    async fn close_requests(&mut self) -> Result<(), Error> {
        self.close_questions().await?;
        for reply in self.permissions.cancel(self.turn) {
            self.writes.send(reply)?;
        }
        Ok(())
    }
}
