//! Retry: sends a failed turn's prompt again as a new turn, in one action,
//! leaving the composer's draft alone. Offered only where the thread copy
//! says it is safe (`Thread::retry`).

use avcode_events::ThreadId;
use gpui_kit::*;

use super::WorkspaceView;

impl WorkspaceView {
    pub(crate) fn retry_turn(
        &mut self,
        id: &ThreadId,
        item: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self
            .active_index()
            .filter(|&index| &self.tabs[index].info.id == id)
        else {
            return;
        };
        if !self.can_send(index) {
            return;
        }
        let tab = &self.tabs[index];
        let text = match tab.copy.borrow().retry(item) {
            crate::thread::retry::Retry::Offer(text) => text.to_owned(),
            _ => return,
        };
        if tab.running() || tab.sending() || !tab.ready() {
            return;
        }
        if self.model_pick_waiting(index, cx) {
            return;
        }
        let request = self.request_id();
        if let Some(command) = self.tabs[index].prepare_prompt(text, Some(request)) {
            // The composer's draft is the person's own, even when it
            // matches the prompt sent again: the receipt never clears it.
            self.tabs[index].submission.keep_draft();
            if self.send_command(command) {
                self.tabs[index].list.set_follow_mode(FollowMode::Tail);
            }
        }
        self.focus_input(window, cx);
        cx.notify();
    }
}
