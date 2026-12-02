//! Refresh a permission card when its named tool input becomes available or changes.

use avcode_events::{Command, ThreadId};

use crate::permission::full_input::{Answer, FullInput, Saved};
use crate::thread_tab::PageKind;

use super::{WorkspaceView, selected};

impl WorkspaceView {
    pub(in crate::view) fn load_decision_history(&mut self, index: usize) {
        if self.tabs[index].history.detached() {
            self.load_permission_input(index);
            return;
        }
        if self.visible_thread_index() != Some(index) {
            if self.attention_needs_older_page(index) && self.tabs[index].history.retry().is_none()
            {
                self.request_history(index, PageKind::Older);
            }
            return;
        }
        self.load_permission_input(index);
        let tab = &self.tabs[index];
        if !tab.history.has_older() || tab.history.retry().is_some() {
            return;
        }
        let older_question = self.summary(&tab.info.id).is_some_and(|summary| {
            let copy = tab.copy.borrow();
            summary.pending_questions.iter().any(|question| {
                copy.pending_question(&question.id).is_none()
                    && !copy.question_resolved(&question.id)
            })
        });
        let older_permission = self.summary(&tab.info.id).is_some_and(|summary| {
            summary
                .pending_permissions
                .iter()
                .any(|request| tab.permission_needs_history(&request.id))
        });
        if older_permission
            || older_question
            || selected(tab).is_some_and(|id| tab.permission_needs_history(&id))
        {
            self.request_history(index, PageKind::Older);
        }
    }

    /// Reads back the withheld input of the shown request, once for the
    /// call as it is now, so the card can show all of it before Allow.
    fn load_permission_input(&mut self, index: usize) {
        let tab = &self.tabs[index];
        let Some(id) = selected(tab) else {
            return;
        };
        let saved = tab.copy.borrow().permission_tool(&id).and_then(Saved::of);
        let Some(saved) = saved.filter(|saved| {
            !tab.permission_inputs
                .get(&id)
                .is_some_and(|input| input.reads(*saved))
        }) else {
            return;
        };
        let thread = tab.info.id.clone();
        let requests: Vec<_> = saved
            .entries()
            .into_iter()
            .map(|seq| (self.request_id(), seq))
            .collect();
        self.tabs[index]
            .permission_inputs
            .insert(id.clone(), FullInput::new(saved, requests.clone()));
        for (request, seq) in requests {
            let command = Command::ReadToolContent {
                thread: thread.clone(),
                seq,
                request,
            };
            if !self.send_command(command) {
                if let Some(input) = self.tabs[index].permission_inputs.get_mut(&id) {
                    input.interrupted();
                }
                return;
            }
        }
    }

    /// Takes an answer for a withheld permission input, or gives it back
    /// when it was for something else.
    pub(in crate::view) fn finish_permission_input(
        &mut self,
        thread: &ThreadId,
        answer: Answer,
    ) -> Result<(), Answer> {
        let Some(index) = self.tab_index(thread) else {
            return Err(answer);
        };
        let tab = &mut self.tabs[index];
        let Some(id) = tab
            .permission_inputs
            .iter()
            .find_map(|(id, input)| input.awaits(answer.request).then(|| id.clone()))
        else {
            return Err(answer);
        };
        let copy = tab.copy.borrow();
        let call = copy
            .pending_permission(&id)
            .and_then(|_| copy.permission_tool(&id));
        match (call, tab.permission_inputs.get_mut(&id)) {
            (Some(call), Some(input)) => input.receive(answer, call),
            _ => {
                drop(copy);
                tab.permission_inputs.remove(&id);
            }
        }
        Ok(())
    }

    pub(in crate::view) fn permission_history_applied(&mut self, thread: &ThreadId) {
        self.permissions.thread.invalidate(thread);
    }
}
