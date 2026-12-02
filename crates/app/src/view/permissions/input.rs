//! Load waiting evidence one reply at a time, independently of history.

use avcode_events::{Command, PermissionId, RequestId, ThreadId};
use gpui_kit::{App, Context};

use crate::permission::full_input::{Answer, FullInput};
use crate::thread::questions::DecisionId;

use super::{WorkspaceView, selected_decision};

#[derive(Default)]
pub(super) struct ReadGate(Option<(ThreadId, RequestId)>);

impl ReadGate {
    fn begin(&mut self, thread: &ThreadId, request: RequestId) -> bool {
        if self.0.is_some() {
            return false;
        }
        self.0 = Some((thread.clone(), request));
        true
    }

    fn finish(&mut self, thread: &ThreadId, request: RequestId) -> bool {
        if self
            .0
            .as_ref()
            .is_some_and(|(owner, key)| owner == thread && *key == request)
        {
            self.0 = None;
            true
        } else {
            false
        }
    }
}

impl WorkspaceView {
    pub(in crate::view) fn decision_read_in_flight(&self) -> bool {
        self.permissions.read.0.is_some()
    }

    pub(in crate::view) fn send_decision_read(
        &mut self,
        thread: &ThreadId,
        request: RequestId,
        command: Command,
    ) -> bool {
        if !self.permissions.read.begin(thread, request) {
            return false;
        }
        if self.send_command(command) {
            return true;
        }
        self.permissions.read.finish(thread, request);
        false
    }

    pub(in crate::view) fn finish_decision_read(
        &mut self,
        thread: &ThreadId,
        request: RequestId,
    ) -> bool {
        self.permissions.read.finish(thread, request)
    }

    pub(in crate::view) fn decision_read_owner(&self, request: RequestId) -> Option<ThreadId> {
        self.permissions
            .read
            .0
            .as_ref()
            .filter(|(_, waiting)| *waiting == request)
            .map(|(thread, _)| thread.clone())
    }

    pub(in crate::view) fn continue_decision_reads(&mut self, cx: &App) {
        if let Some(index) = self.visible_thread_index() {
            self.load_waiting_decisions(index);
        }
        self.load_attention_reviews(cx);
    }

    pub(in crate::view) fn load_waiting_decisions(&mut self, index: usize) {
        if self.conversation.disconnected
            || self.decision_read_in_flight()
            || self.visible_thread_index() != Some(index)
            || !self.decision_exposed(&self.tabs[index])
        {
            return;
        }
        let thread = self.tabs[index].info.id.clone();
        match selected_decision(&self.tabs[index]) {
            Some(DecisionId::Permission(id)) => self.load_permission_review(index, &id),
            Some(DecisionId::Question(id)) => self.load_question(&thread, &id),
            None => {}
        }
    }

    pub(in crate::view) fn load_permission_review(&mut self, index: usize, id: &PermissionId) {
        if self.decision_read_in_flight() {
            return;
        }
        if let Some(seq) = self.tabs[index].permission_read_needed(id) {
            let request = self.request_id();
            let thread = self.tabs[index].info.id.clone();
            if self.send_decision_read(
                &thread,
                request,
                Command::ReadPermissionReview {
                    thread: thread.clone(),
                    id: id.clone(),
                    seq,
                    request,
                },
            ) {
                self.tabs[index].begin_permission_read(id, request);
            }
            return;
        }
        self.load_permission_input(index, id);
    }

    fn load_permission_input(&mut self, index: usize, id: &PermissionId) {
        let tab = &self.tabs[index];
        let Some(saved) = tab.saved_permission_input(id) else {
            return;
        };
        if !tab
            .permission_inputs
            .get(id)
            .is_some_and(|input| input.reads(saved))
        {
            let requests = saved
                .entries()
                .into_iter()
                .map(|seq| (self.request_id(), seq))
                .collect();
            self.tabs[index]
                .permission_inputs
                .insert(id.clone(), FullInput::new(saved, requests));
        }
        self.load_next_original(index, id);
    }

    fn load_next_original(&mut self, index: usize, id: &PermissionId) {
        let tab = &self.tabs[index];
        let Some((request, seq)) = tab.permission_inputs.get(id).and_then(FullInput::next_read)
        else {
            return;
        };
        let thread = tab.info.id.clone();
        self.send_decision_read(
            &thread,
            request,
            Command::ReadToolContent {
                thread: thread.clone(),
                seq,
                request,
            },
        );
    }

    pub(crate) fn permission_retry_button(
        thread: &ThreadId,
        id: &PermissionId,
        cx: &Context<Self>,
    ) -> gpui_kit::AnyElement {
        use crate::surface::texture_button::{self, Tone};
        use gpui_kit::{
            IntoElement,
            component::{Sizable as _, button::Button},
        };
        let thread = thread.clone();
        let id = id.clone();
        texture_button::adopt(
            "permission-retry-review",
            Button::new("permission-retry-review")
                .small()
                .label("Retry review")
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.retry_permission_details(&thread, &id, cx);
                })),
            Tone::Ghost,
            crate::theme::scale::radius::SM,
            cx,
        )
        .into_any_element()
    }

    pub(crate) fn retry_permission_details(
        &mut self,
        thread: &ThreadId,
        id: &PermissionId,
        cx: &mut Context<Self>,
    ) {
        if let Some(index) = self.tab_index(thread) {
            self.tabs[index].retry_permission_read(id);
            self.continue_decision_reads(cx);
            cx.notify();
        }
    }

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
        let Some(mut input) = tab.permission_inputs.remove(&id) else {
            return Err(answer);
        };
        if let Some(call) = tab.permission_evidence(&id) {
            input.receive(answer, call);
            if input.unavailable() {
                tab.reject_permission_original(&id);
            } else {
                tab.permission_inputs.insert(id, input);
            }
        }
        Ok(())
    }

    pub(in crate::view) fn reject_permission_read(
        &mut self,
        thread: &ThreadId,
        request: RequestId,
    ) -> bool {
        self.tab_index(thread).is_some_and(|index| {
            self.tabs[index].reject_permission_read(request)
                || self
                    .finish_permission_input(
                        thread,
                        Answer {
                            seq: avcode_events::Seq::FIRST,
                            request,
                            content: None,
                            raw_input: None,
                        },
                    )
                    .is_ok()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lag_cannot_accumulate_more_than_one_evidence_reply() {
        let thread = ThreadId::new("waiting");
        let mut gate = ReadGate::default();
        let admitted = (1..=64)
            .filter(|request| gate.begin(&thread, RequestId(*request)))
            .count();
        let bytes = admitted * avcode_events::MAX_DECISION_REPLY_BYTES;
        assert_eq!(bytes, 9_437_184);
        assert!(!gate.finish(&thread, RequestId(2)));
        assert!(gate.finish(&thread, RequestId(1)));
        assert!(gate.begin(&thread, RequestId(65)));
    }
}
