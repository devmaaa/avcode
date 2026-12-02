//! How a sent deletion reaches its outcome: receipts ask for a thread
//! list, the list decides ([`super::pending_delete`]), and a deletion with
//! no outcome past the writer's bound says so and offers Check again.

use avcode_events::{EngineEvent, RequestId};
use gpui_kit::*;

use super::WorkspaceView;
use super::pending_delete::Outcome;
use crate::view::draft_saves::WRITER_BOUND;

/// Under the closed composer once the bound passed with no outcome.
pub(in crate::view) const UNCONFIRMED: &str =
    "avcode hasn’t confirmed this deletion yet. Your draft is kept until it has.";
/// Told when a list shows a refused deletion's thread still there.
const KEPT: &str = "Couldn’t delete the thread. It is still here.";

impl WorkspaceView {
    /// Past the bound with no outcome, the composer says so.
    pub(in crate::view) fn bound_deletion(&mut self, wait: RequestId, cx: &mut Context<Self>) {
        cx.spawn(async move |view, cx| {
            cx.background_executor().timer(WRITER_BOUND).await;
            let _ = view.update(cx, |view, cx| {
                if view.shell.deletions.bound_passed(wait) {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Every event passes the command queue first; a deletion's success
    /// receipt is noted here.
    pub(in crate::view) fn receive_command_event(&mut self, event: &mut EngineEvent) -> bool {
        self.commands.received(event);
        self.deletion_completed(event)
    }

    /// A success receipt: it decides nothing while the thread is listed;
    /// a list is asked for.
    fn deletion_completed(&mut self, event: &EngineEvent) -> bool {
        let EngineEvent::CommandCompleted { request } = event else {
            return false;
        };
        let matched = self.shell.deletions.receipt(*request, false);
        if matched {
            self.ask_deletion_list();
        }
        matched
    }

    /// A refusal: the list asked for now decides whether the thread stays.
    pub(in crate::view) fn deletion_refused(&mut self, request: RequestId) -> bool {
        let matched = self.shell.deletions.receipt(request, true);
        if matched {
            self.ask_deletion_list();
        }
        matched
    }

    /// Check again: a new list decides every sent deletion. The engine
    /// offers no read of a command's state; the list is that read.
    pub(crate) fn check_deletions(&mut self, cx: &mut Context<Self>) {
        if self.shell.deletions.check_again() {
            self.ask_deletion_list();
        }
        cx.notify();
    }

    /// Asks for a thread list for the deletions that want one, unless a list
    /// is already out: the deletions then wait for the next one.
    fn ask_deletion_list(&mut self) {
        if self.pending_list.is_some() {
            return;
        }
        self.refresh_threads();
        if let Some(request) = self.pending_list {
            self.shell.deletions.list_asked(request);
        }
    }

    /// The list asked for as `request` arrived and the threads it no longer
    /// has are gone. It decides the deletions that waited for it.
    pub(in crate::view) fn deletion_list_arrived(&mut self, request: RequestId) {
        for outcome in self.shell.deletions.listed(request) {
            if outcome == Outcome::Stays {
                self.shell.notice.get_or_insert_with(|| KEPT.into());
            }
        }
        if self.shell.deletions.wants_list() {
            self.ask_deletion_list();
        }
    }
}
