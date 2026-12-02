//! Presentation and replay state for the shared permission review.

use std::time::Instant;

use avcode_events::PermissionId;

use super::{Replay, ThreadTab};
use crate::permission::allow_rule::{Presentation, Presented};
use crate::permission::subject::{self, History, Review};

impl ThreadTab {
    pub(crate) fn permission_review(&self, id: &PermissionId) -> Option<Review> {
        let copy = self.copy.borrow();
        let current = self.history.is_current(copy.last_seq());
        let older = self.permission_needs_history(id);
        let history = if self.history.retry().is_some() && (!current || older) {
            History::Unavailable
        } else if self.replay != Replay::Ready || !current || older {
            History::Loading
        } else {
            History::Current
        };
        subject::review(&copy, id, history, self.permission_inputs.get(id))
    }

    pub(crate) fn permission_needs_history(&self, id: &PermissionId) -> bool {
        self.history.live_has_older() && self.copy.borrow().permission_call_before_window(id)
    }

    pub(crate) fn permission_presented(&self, id: &PermissionId) -> Option<Presented> {
        let drawn = self.conversation.presented.take();
        self.conversation.presented.set(drawn.clone());
        drawn.and_then(|(drawn, presented)| (&drawn == id).then_some(presented))
    }

    pub(crate) fn present_permission(
        &self,
        id: &PermissionId,
        review: &Review,
        presentation: Presentation,
        now: Instant,
    ) -> Option<Presented> {
        let presented = review.present(self.permission_presented(id), presentation, now);
        self.conversation
            .presented
            .set(presented.map(|presented| (id.clone(), presented)));
        presented
    }
}
