//! Keeps saving prompt output while Claude confirms a mode change.

use tokio::sync::mpsc;

use super::super::connection::CONTROL_WAIT;
use super::{Error, Exchange, Frame, Mode, Turn};
use crate::driver::reply_wait::ReplyWait;

const MAX_DEFERRED_FRAMES: usize = 16;

impl Exchange<'_> {
    pub(super) async fn wait_for_mode(&mut self, desired: Mode) -> Result<(), Error> {
        let previous = self.connection.mode();
        let mut activity = self.connection.activity();
        let reply = self.connection.set_mode_during(desired, Some(self.turn));
        tokio::pin!(reply);
        let mut wait = ReplyWait::new(
            Some(self.turn),
            CONTROL_WAIT,
            "Claude Code to acknowledge its permission mode",
        );
        loop {
            tokio::select! {
                biased;
                result = &mut reply => return result,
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
                frame = receive(self.turn, &mut self.route.frames) => {
                    let frame = frame.ok_or_else(|| self.connection.reader_error())?;
                    wait.received(Some(self.turn));
                    self.during_mode(frame).await?;
                }
                Ok(()) = activity.changed() => wait.received(Some(self.turn)),
                () = wait.expires(Some(self.turn)) => return Err(self.connection.mode_timeout(previous)),
            }
        }
    }
    async fn during_mode(&mut self, frame: Frame) -> Result<(), Error> {
        if matches!(frame, Frame::InitialMode(_) | Frame::ReportedMode(_)) {
            if self.queued.len() >= MAX_DEFERRED_FRAMES {
                return Err(Error::ModeMismatch);
            }
            self.queued.push_back(frame);
        } else if self.end_after_mode.is_none() {
            self.end_after_mode = self.read_output_frame(Some(frame)).await.transpose();
        }
        Ok(())
    }
}

async fn receive(turn: &Turn, frames: &mut mpsc::Receiver<Frame>) -> Option<Frame> {
    turn.output_ready().await;
    frames.recv().await
}
