//! Read the exact waiting question for the Decision Deck and Needs you.

use std::collections::{HashMap, HashSet};

use avcode_events::{
    Command, QuestionId, QuestionRequest, ReplayPage, RequestId, Seq, ThreadEvent, ThreadId,
    ThreadLogPage,
};

use super::WorkspaceView;
use crate::permission::visible_controls;

type Key = (ThreadId, QuestionId, Seq);

#[derive(Default)]
pub(super) struct Previews(HashMap<Key, Preview>);

enum Preview {
    Loading(RequestId),
    Ready(QuestionRequest),
    Unavailable,
}

impl WorkspaceView {
    pub(super) fn load_question_previews(&mut self) {
        let active = self
            .shell
            .summaries
            .values()
            .flat_map(|thread| {
                thread
                    .pending_questions
                    .iter()
                    .map(|question| (thread.info.id.clone(), question.id.clone(), question.seq))
            })
            .collect::<HashSet<_>>();
        self.shell
            .question_previews
            .0
            .retain(|key, _| active.contains(key));
        for (thread, id, _) in active {
            self.load_question(&thread, &id);
        }
    }

    pub(in crate::view) fn load_question(&mut self, thread: &ThreadId, id: &QuestionId) {
        let Some(seq) = self.question_sequence(thread, id) else {
            return;
        };
        let key = (thread.clone(), id.clone(), seq);
        if self.shell.question_previews.0.contains_key(&key) {
            return;
        }
        let request = self.request_id();
        let command = Command::ReplayThread {
            thread: thread.clone(),
            after: None,
            page: Some(ReplayPage {
                before: Some(seq.next()),
                limit: 1,
                forward: false,
            }),
            request: Some(request),
        };
        if self.send_command(command) {
            self.shell
                .question_previews
                .0
                .insert(key, Preview::Loading(request));
        }
    }

    pub(in crate::view) fn question_sequence(
        &self,
        thread: &ThreadId,
        id: &QuestionId,
    ) -> Option<Seq> {
        self.summary(thread)?
            .pending_questions
            .iter()
            .find(|question| &question.id == id)
            .map(|question| question.seq)
    }

    pub(in crate::view) fn waiting_question(
        &self,
        thread: &ThreadId,
        id: &QuestionId,
    ) -> Option<&QuestionRequest> {
        let seq = self.question_sequence(thread, id)?;
        match self
            .shell
            .question_previews
            .0
            .get(&(thread.clone(), id.clone(), seq))?
        {
            Preview::Ready(question) => Some(question),
            _ => None,
        }
    }

    pub(in crate::view) fn receive_question_preview(
        &mut self,
        thread: &ThreadId,
        receipt: Option<RequestId>,
        page: &ThreadLogPage,
    ) -> bool {
        let Some((key, preview)) = self.shell.question_previews.pending(Some(thread), receipt)
        else {
            return false;
        };
        *preview = page
            .entries
            .iter()
            .find_map(|entry| {
                if entry.seq == key.2
                    && let ThreadEvent::QuestionRequested { id, question } = &entry.event
                    && id == &key.1
                {
                    return Some(question.clone());
                }
                None
            })
            .map_or(Preview::Unavailable, Preview::Ready);
        true
    }

    pub(in crate::view) fn reject_question_preview(
        &mut self,
        thread: Option<&ThreadId>,
        request: RequestId,
    ) -> bool {
        let Some((_, preview)) = self.shell.question_previews.pending(thread, Some(request)) else {
            return false;
        };
        *preview = Preview::Unavailable;
        true
    }

    pub(super) fn attention_question_text(
        &self,
        thread: &ThreadId,
        question: &avcode_events::PendingQuestionSummary,
    ) -> String {
        self.waiting_question(thread, &question.id)
            .and_then(|request| request.questions.first())
            .map_or_else(
                || visible_controls(&question.title).into_owned(),
                |first| visible_controls(&first.text).into_owned(),
            )
    }

    pub(in crate::view) fn forget_question_sources(&mut self, thread: &ThreadId) {
        self.shell
            .question_previews
            .0
            .retain(|(owner, _, _), _| owner != thread);
    }

    pub(in crate::view) fn retain_waiting_questions(
        &mut self,
        summary: &avcode_events::ThreadSummary,
    ) {
        self.retain_question_forms(summary);
        self.shell
            .question_previews
            .0
            .retain(|(thread, id, seq), _| {
                thread != &summary.info.id
                    || summary
                        .pending_questions
                        .iter()
                        .any(|question| &question.id == id && &question.seq == seq)
            });
    }
}

impl Previews {
    fn pending(
        &mut self,
        thread: Option<&ThreadId>,
        receipt: Option<RequestId>,
    ) -> Option<(&Key, &mut Preview)> {
        let receipt = receipt?;
        self.0.iter_mut().find(|(key, preview)| {
            thread.is_none_or(|thread| thread == &key.0)
                && matches!(preview, Preview::Loading(request) if *request == receipt)
        })
    }
}
