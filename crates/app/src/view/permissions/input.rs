//! Look up the current decision and its saved evidence independently of history.

use avcode_events::{Command, PermissionId, RequestId, ThreadId};

use crate::permission::full_input::{Answer, FullInput, Saved};
use crate::thread::questions::DecisionId;

use super::{WorkspaceView, selected_decision};

impl WorkspaceView {
    pub(in crate::view) fn load_waiting_decisions(&mut self, index: usize) {
        if self.conversation.disconnected {
            return;
        }
        let thread = self.tabs[index].info.id.clone();
        if self.visible_thread_index() == Some(index) {
            match selected_decision(&self.tabs[index]) {
                Some(DecisionId::Permission(id)) => self.load_permission_review(index, &id),
                Some(DecisionId::Question(id)) => self.load_question(&thread, &id),
                None => {}
            }
            return;
        }
        if self.attention_follows(&thread) {
            let ids = self
                .shell
                .attention
                .visible_keys()
                .filter(|key| key.thread == thread)
                .map(|key| key.permission.clone())
                .collect::<Vec<_>>();
            for id in ids {
                self.load_permission_review(index, &id);
            }
        }
    }

    fn load_permission_review(&mut self, index: usize, id: &PermissionId) {
        if let Some(seq) = self.tabs[index].permission_read_needed(id) {
            let request = self.request_id();
            let thread = self.tabs[index].info.id.clone();
            if self.send_command(Command::ReadPermissionReview {
                thread,
                id: id.clone(),
                seq,
                request,
            }) {
                self.tabs[index].begin_permission_read(id, request);
            }
        }
        self.load_permission_input(index, id);
    }

    fn load_permission_input(&mut self, index: usize, id: &PermissionId) {
        let tab = &self.tabs[index];
        let saved = tab.permission_evidence(id).and_then(Saved::of);
        let Some(saved) = saved.filter(|saved| {
            !tab.permission_inputs
                .get(id)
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
            if !self.send_command(Command::ReadToolContent {
                thread: thread.clone(),
                seq,
                request,
            }) {
                if let Some(input) = self.tabs[index].permission_inputs.get_mut(id) {
                    input.interrupted();
                }
                return;
            }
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
            tab.permission_inputs.insert(id, input);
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
