//! Project question requests and their durable resolutions into the thread.

use std::collections::{BTreeSet, HashMap};

use avcode_events::{
    PermissionId, QuestionDeclineReason, QuestionId, QuestionOutcome, QuestionRequest, ThreadEvent,
};

use super::{Applied, Item, Thread};
use crate::permission::visible_controls;

/// How a question ended, in the words its row states.
pub(crate) fn outcome_label(outcome: &QuestionOutcome) -> &'static str {
    match outcome {
        QuestionOutcome::Answered { .. } => "Answered",
        QuestionOutcome::Declined => "Declined",
        QuestionOutcome::Withdrawn => "Withdrawn by the harness",
        QuestionOutcome::TurnEnded => "Closed when the turn ended",
        QuestionOutcome::Interrupted => "Interrupted by restart",
        QuestionOutcome::Unknown => "Question closed",
    }
}

/// The values given to question `key`, exactly as answered: each selected
/// label, then the typed text. The row draws each as its own exact value.
pub(crate) fn answer_values<'a>(
    outcome: &'a QuestionOutcome,
    key: Option<&str>,
) -> Option<Vec<&'a str>> {
    let QuestionOutcome::Answered { answers } = outcome else {
        return None;
    };
    let answer = answers.iter().find(|answer| key == Some(&answer.key))?;
    Some(
        answer
            .selected
            .iter()
            .chain(answer.text.iter())
            .map(String::as_str)
            .collect(),
    )
}

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub(crate) enum DecisionId {
    Permission(PermissionId),
    Question(QuestionId),
}

/// An ordered projection of waiting decisions, with its permission-only
/// view for a thread that is still catching up.
#[derive(Debug, Default)]
pub(super) struct Decisions {
    #[cfg(feature = "snapshots")]
    ids: Vec<DecisionId>,
    pub(super) grants: HashMap<String, usize>,
}

#[derive(Debug, Default)]
pub(super) struct Questions {
    rows: HashMap<QuestionId, usize>,
    pending: BTreeSet<usize>,
    orphaned: HashMap<QuestionId, QuestionOutcome>,
}

impl Questions {
    pub(super) fn outcome_without_request(&self, id: &QuestionId) -> Option<&QuestionOutcome> {
        self.orphaned.get(id)
    }
}

impl Thread {
    #[cfg(feature = "snapshots")]
    pub(crate) fn pending_decisions(&self) -> Vec<DecisionId> {
        self.decisions().ids.clone()
    }

    pub(super) fn decisions(&self) -> &Decisions {
        self.decisions.get_or_init(|| {
            let mut result = Decisions::default();
            for &index in self.pending.union(&self.questions.pending) {
                match &self.items[index] {
                    Item::Permission {
                        #[cfg(feature = "snapshots")]
                        id,
                        grant,
                        options,
                        ..
                    } => {
                        if let Some(grant) = grant
                            && options.iter().any(|option| {
                                option.kind == avcode_events::PermissionOptionKind::AllowOnce
                            })
                        {
                            *result.grants.entry(grant.clone()).or_default() += 1;
                        }
                        #[cfg(feature = "snapshots")]
                        result.ids.push(DecisionId::Permission(id.clone()));
                    }
                    #[cfg(feature = "snapshots")]
                    Item::Question { id, .. } => {
                        result.ids.push(DecisionId::Question(id.clone()));
                    }
                    _ => {}
                }
            }
            result
        })
    }

    pub(crate) fn pending_decision_count(&self) -> usize {
        self.pending.len() + self.questions.pending.len()
    }

    #[cfg(any(test, feature = "snapshots"))]
    pub(crate) fn pending_question(&self, id: &QuestionId) -> Option<&QuestionRequest> {
        let index = self.questions.rows.get(id)?;
        match self.items.get(*index)? {
            Item::Question {
                request,
                outcome: None,
                ..
            } => Some(request),
            _ => None,
        }
    }

    pub(super) fn has_question_request(&self, id: &QuestionId) -> bool {
        self.questions.rows.contains_key(id)
    }

    pub(super) fn question_owner(&self, id: &QuestionId) -> Option<&str> {
        match self.items.get(*self.questions.rows.get(id)?)? {
            Item::Question { request, .. } => request.subagent.as_deref(),
            _ => None,
        }
    }

    pub(super) fn apply_question(&mut self, event: &ThreadEvent) -> Option<Applied> {
        Some(match event {
            ThreadEvent::QuestionRequested { id, question } => self.ask(id, question),
            ThreadEvent::QuestionResolved { id, outcome } => self.resolve_question(id, outcome),
            ThreadEvent::QuestionDeclined {
                reason,
                harness,
                host,
                ..
            } => self.push(Item::QuestionNotice(notice_text(
                *reason,
                harness,
                host.as_deref(),
            ))),
            _ => return None,
        })
    }

    fn ask(&mut self, id: &QuestionId, question: &QuestionRequest) -> Applied {
        if self.questions.rows.contains_key(id) {
            return Applied::Skipped;
        }
        let index = self.items.len();
        self.questions.rows.insert(id.clone(), index);
        let outcome = self.questions.orphaned.remove(id);
        if outcome.is_none() {
            self.questions.pending.insert(index);
            self.decisions.take();
        }
        self.push(Item::Question {
            id: id.clone(),
            request: question.clone(),
            outcome,
        })
    }

    fn resolve_question(&mut self, id: &QuestionId, value: &QuestionOutcome) -> Applied {
        let Some(&index) = self.questions.rows.get(id) else {
            self.questions
                .orphaned
                .entry(id.clone())
                .or_insert_with(|| value.clone());
            return Applied::Other;
        };
        let Item::Question { outcome, .. } = &mut self.items[index] else {
            return Applied::Skipped;
        };
        if outcome.is_some() {
            return Applied::Skipped;
        }
        *outcome = Some(value.clone());
        self.questions.pending.remove(&index);
        self.decisions.take();
        Applied::Changed(index)
    }
}

fn notice_text(reason: QuestionDeclineReason, harness: &str, host: Option<&str>) -> String {
    let harness = visible_controls(harness);
    match reason {
        QuestionDeclineReason::Secret => format!(
            "{harness} asked for a secret. Answer secret requests in the harness’s own CLI."
        ),
        QuestionDeclineReason::Link => {
            let target = host.map_or_else(|| "a link".into(), visible_controls);
            format!("{harness} asked you to open {target}. avcode declined the request.")
        }
        QuestionDeclineReason::Form => {
            format!("{harness} asked for a form that avcode could not show.")
        }
        QuestionDeclineReason::Shape => {
            format!("{harness} asked a question that avcode could not show.")
        }
        QuestionDeclineReason::OutsideTurn => {
            format!("{harness} asked a question outside the running turn. avcode declined it.")
        }
        QuestionDeclineReason::Unknown => format!("avcode declined a question from {harness}."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_answer_value_stays_its_own_value() {
        let outcome = QuestionOutcome::Answered {
            answers: vec![avcode_events::QuestionResponse {
                key: "target".into(),
                selected: vec!["a · b".into(), "c".into()],
                text: Some("d\u{200b}".into()),
            }],
        };
        assert_eq!(
            answer_values(&outcome, Some("target")),
            Some(vec!["a · b", "c", "d\u{200b}"])
        );
        assert_eq!(answer_values(&outcome, Some("other")), None);
        assert_eq!(
            answer_values(&QuestionOutcome::Declined, Some("target")),
            None
        );
    }
    use avcode_events::{
        Seq, ThreadId, ThreadLogEntry, ToolCall, ToolCallContent, ToolCallId, ToolKind, ToolStatus,
    };

    #[test]
    fn only_a_typed_decline_creates_avcodes_notice() {
        let mut call = ToolCall::new(
            ToolCallId::new("harness"),
            "Question declined",
            ToolKind::Other,
        );
        call.status = ToolStatus::Failed;
        call.content.push(ToolCallContent::Text {
            text: "Codex asked for a secret. avcode does not handle secrets.".into(),
        });
        let decline = ThreadEvent::QuestionDeclined {
            reason: QuestionDeclineReason::Link,
            harness: "Codex\u{202e}".into(),
            host: Some("example\u{200b}.test".into()),
            subagent: None,
        };
        let mut thread = Thread::new(ThreadId::new("thread"));
        for (index, event) in [ThreadEvent::ToolCall(call.clone()), decline]
            .into_iter()
            .enumerate()
        {
            thread.apply(&ThreadLogEntry {
                seq: Seq(index as u64 + 1),
                time_ms: 0,
                event,
            });
        }
        assert!(matches!(
            thread.items(),
            [Item::Tool(actual), Item::QuestionNotice(text)] if *actual == call
                && text == "Codex⟨U+202E⟩ asked you to open example⟨U+200B⟩.test. avcode declined the request."
        ));
        // Copy writes the notice as the row shows it, escapes included,
        // and never the raw invisible characters.
        let copied = crate::thread_markdown::thread("Review", &thread);
        assert!(copied.contains("example⟨U+200B⟩.test"), "{copied}");
        assert!(!copied.contains('\u{200b}') && !copied.contains('\u{202e}'));
    }

    #[test]
    fn a_native_decline_appears_in_its_native_timeline() {
        let mut thread = Thread::new(ThreadId::new("thread"));
        thread.apply(&ThreadLogEntry {
            seq: Seq::FIRST,
            time_ms: 0,
            event: ThreadEvent::QuestionDeclined {
                reason: QuestionDeclineReason::Unknown,
                harness: "Codex".into(),
                host: None,
                subagent: Some("reviewer".into()),
            },
        });
        assert!(matches!(thread.items(), [Item::Subagent { id, .. }] if id == "reviewer"));
        let native = thread.native.get("reviewer").expect("native timeline");
        assert!(matches!(
            native.timeline.items(),
            [Item::QuestionNotice(text)] if text == "avcode declined a question from Codex."
        ));
    }

    #[test]
    fn only_question_events_change_pending_state_and_the_first_resolution_wins() {
        for resolution in [
            QuestionOutcome::Answered { answers: vec![] },
            QuestionOutcome::Declined,
            QuestionOutcome::Withdrawn,
            QuestionOutcome::TurnEnded,
            QuestionOutcome::Interrupted,
        ] {
            for resolve_first in [false, true] {
                let id = QuestionId("q".into());
                let ask = ThreadEvent::QuestionRequested {
                    id: id.clone(),
                    question: QuestionRequest::default(),
                };
                let resolve = ThreadEvent::QuestionResolved {
                    id: id.clone(),
                    outcome: resolution.clone(),
                };
                let events = if resolve_first {
                    [resolve, ask.clone()]
                } else {
                    [ask.clone(), resolve]
                };
                let mut thread = Thread::new(ThreadId::new("thread"));
                for (i, event) in events.into_iter().chain([ask]).enumerate() {
                    thread.apply(&ThreadLogEntry {
                        seq: Seq(i as u64 + 1),
                        time_ms: 0,
                        event,
                    });
                    assert_eq!(
                        thread.pending_question(&id).is_some(),
                        i == 0 && !resolve_first
                    );
                }
                assert!(
                    matches!(thread.items(), [Item::Question { outcome: Some(actual), .. }] if actual == &resolution)
                );
            }
        }
    }
}
