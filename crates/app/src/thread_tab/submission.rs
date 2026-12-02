//! Commands awaiting acceptance or rejection in one thread.

use avcode_events::{Command, RejectionKind, RequestId};

use super::{Replay, ThreadTab};
use crate::composer::submission::{self, Submission};

impl ThreadTab {
    pub(crate) fn prepare_prompt(
        &mut self,
        text: String,
        request: Option<RequestId>,
    ) -> Option<Command> {
        if self.engine_gone || (request.is_some() && self.running()) || text.trim().is_empty() {
            return None;
        }
        if submission::too_long(text.len()) {
            self.notice = Some("The message exceeds 256 KiB. Shorten it and try again.".into());
            return None;
        }
        if !self.submission.start(text.clone(), request) {
            return None;
        }
        self.notice = None;
        self.return_while_running = false;
        Some(Command::SendPrompt {
            thread: self.info.id.clone(),
            text,
            request,
        })
    }

    pub(crate) fn sending(&self) -> bool {
        self.submission.pending()
    }

    pub(crate) fn can_stop(&self) -> bool {
        self.sending() || self.running() || self.stop.active() || self.background_can_stop()
    }

    fn background_can_stop(&self) -> bool {
        use crate::thread::Item;
        use avcode_events::{DriverSpec, ToolStatus};

        if self.engine_gone || self.save_failed || self.info.driver != DriverSpec::Antigravity {
            return false;
        }
        let copy = self.copy.borrow();
        copy.native.has_background()
            || copy.items().iter().any(|item| match item {
                Item::Tool(call) => call.status == ToolStatus::Background,
                Item::Permission { outcome, .. } => outcome.is_none(),
                Item::Question { outcome, .. } => outcome.is_none(),
                _ => false,
            })
    }

    pub(crate) fn accept_stop(&mut self, request: RequestId) -> bool {
        let accepted = self.stop.accept(request);
        if accepted && !self.running() && !self.sending() {
            self.stop.end();
        }
        accepted
    }

    /// Whether the turn is stopping: this window asked to stop it, or the
    /// thread's log says a stop reached it, whoever asked
    /// (`ThreadEvent::TurnStopRequested`).
    pub(crate) fn stopping(&self) -> bool {
        self.stop.active() || (!self.save_failed && self.copy.borrow().stop_requested())
    }

    pub(crate) fn prepare_stop(&mut self, request: RequestId) -> Option<Command> {
        if !self.can_stop() || !self.stop.begin(request) {
            return None;
        }
        if self.opening {
            self.submission.keep_draft();
        }
        self.stop_seeding();
        Some(Command::CancelTurn {
            thread: self.info.id.clone(),
            request: Some(request),
        })
    }

    pub(crate) fn reject_stop(&mut self, request: RequestId, kind: RejectionKind) -> bool {
        if !self.stop.reject(request, kind) {
            return false;
        }
        if let Some(notice) = submission::stop_notice(kind) {
            self.notice = Some(notice.into());
        }
        true
    }

    pub(crate) fn connection_lost(&mut self) {
        self.engine_gone = true;
        self.submission = Submission::Idle;
        self.stop.end();
        self.stop_seeding();
        self.history.disconnect();
        self.tool_review.borrow_mut().interrupted();
        for input in self.permission_inputs.values_mut() {
            input.interrupted();
        }
        if self.replay == Replay::Waiting {
            self.replay = Replay::Failed;
        }
    }
}
