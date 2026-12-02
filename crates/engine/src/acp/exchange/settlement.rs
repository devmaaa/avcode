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
            self.close_requests(connection).await?;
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
        while let Some((_, at)) = &self.mode_request {
            let message = tokio::select! {
                biased;
                () = tokio::time::sleep_until(*at) => return Err(Error::TimedOut("permission mode")),
                reply = self.permissions.answer(), if !self.permissions.is_empty() => {
                    self.permission_answer(connection, reply).await?;
                    continue;
                }
                (id, reply, outcome) = self.questions.next() => {
                    Self::send_question(connection, &id, reply, outcome).await?;
                    continue;
                }
                message = inbox.receive(connection) => message?,
            };
            self.message(connection, inbox, None, &message).await?;
        }
        Ok(())
    }

    pub(super) async fn cancel(
        &mut self,
        connection: &Connection,
        grace: Duration,
    ) -> Result<(), Error> {
        let deadline = Instant::now() + grace;
        self.cancel_at = Some(deadline);
        timeout_at(deadline, async {
            connection.send(protocol::cancel(self.session)).await?;
            self.close_requests(connection).await
        })
        .await
        .map_err(|_| Error::CancelTimeout)?
    }

    async fn close_requests(&mut self, connection: &Connection) -> Result<(), Error> {
        self.close_questions(connection).await?;
        for reply in self.permissions.cancel(self.turn) {
            connection.send(reply).await?;
        }
        Ok(())
    }
}
