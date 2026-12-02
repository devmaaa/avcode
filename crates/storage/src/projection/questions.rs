//! Listing information from question requests and their resolutions.

use avcode_events::{
    PendingQuestionSummary, QuestionRequest, ThreadActivity, ThreadEvent, ThreadLogEntry,
};

use super::ThreadProjection;

impl ThreadProjection {
    pub(super) fn project_question(&mut self, entry: &ThreadLogEntry) -> bool {
        match &entry.event {
            ThreadEvent::QuestionRequested { id, question } => {
                self.pending_questions.retain(|pending| pending.id != *id);
                self.pending_questions.push(PendingQuestionSummary {
                    id: id.clone(),
                    title: question_title(question),
                    seq: entry.seq,
                    subagent: question.subagent.clone(),
                });
                self.attention(entry.seq);
            }
            ThreadEvent::QuestionResolved { id, .. } => {
                let previous = self.pending_questions.len();
                self.pending_questions.retain(|pending| pending.id != *id);
                if previous == self.pending_questions.len() {
                    return false;
                }
            }
            _ => return false,
        }
        self.update_waiting_activity();
        true
    }

    pub(super) fn update_waiting_activity(&mut self) {
        if !self.has_live_turn() {
            return;
        }
        self.activity = if !self.pending_permissions.is_empty() {
            ThreadActivity::WaitingForPermission
        } else if self
            .pending_questions
            .iter()
            .any(|question| !question.id.is_asynchronous())
        {
            ThreadActivity::WaitingForQuestion
        } else {
            ThreadActivity::Running
        };
    }
}

fn question_title(request: &QuestionRequest) -> String {
    request
        .title
        .as_deref()
        .into_iter()
        .chain(
            request
                .questions
                .first()
                .map(|question| question.text.as_str()),
        )
        .find_map(|text| {
            text.trim()
                .split(['\n', '\r', '\u{2028}', '\u{2029}'])
                .next()
                .filter(|line| !line.is_empty())
        })
        .unwrap_or("Question")
        .chars()
        .take(160)
        .collect()
}
