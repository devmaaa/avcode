//! Read the first question for the Needs you page without opening its thread.

use std::collections::{HashMap, HashSet};

use avcode_events::{
    Command, QuestionId, ReplayPage, RequestId, Seq, ThreadEvent, ThreadId, ThreadLogPage,
};

use super::WorkspaceView;
use crate::permission::visible_controls;

type Key = (ThreadId, QuestionId, Seq);

#[derive(Default)]
pub(super) struct Previews(HashMap<Key, Preview>);

enum Preview {
    Loading(RequestId),
    Ready(String),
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
        for key in active {
            let (thread, id, seq) = &key;
            if self.shell.question_previews.0.contains_key(&key)
                || self.loaded_question_text(thread, id).is_some()
            {
                continue;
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
            if !self.send_command(command) {
                break;
            }
            self.shell
                .question_previews
                .0
                .insert(key, Preview::Loading(request));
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
                    return question
                        .questions
                        .first()
                        .map(|first| visible_controls(&first.text).into_owned());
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
        self.loaded_question_text(thread, &question.id)
            .or_else(|| {
                match self.shell.question_previews.0.get(&(
                    thread.clone(),
                    question.id.clone(),
                    question.seq,
                ))? {
                    Preview::Ready(text) => Some(text.clone()),
                    _ => None,
                }
            })
            .unwrap_or_else(|| visible_controls(&question.title).into_owned())
    }

    fn loaded_question_text(&self, thread: &ThreadId, id: &QuestionId) -> Option<String> {
        let tab = &self.tabs[self.tab_index(thread)?];
        let copy = tab.copy.borrow();
        let first = copy.pending_question(id)?.questions.first()?;
        Some(visible_controls(&first.text).into_owned())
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
