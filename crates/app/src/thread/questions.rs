//! Project question requests and their durable resolutions into the thread.

use std::collections::{BTreeSet, HashMap};

use avcode_events::{
    PermissionId, QuestionDeclineReason, QuestionId, QuestionOutcome, QuestionRequest, ThreadEvent,
};

use super::{Applied, Item, Thread};
use crate::permission::visible_controls;

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub(crate) enum DecisionId {
    Permission(PermissionId),
    Question(QuestionId),
}

/// An ordered projection of waiting decisions, with its permission-only
/// view for a thread that is still catching up.
#[derive(Debug, Default)]
pub(super) struct Decisions {
    all: Order,
    permissions: Order,
    pub(super) grants: HashMap<String, usize>,
}

#[derive(Debug, Default)]
struct Order {
    ids: Vec<DecisionId>,
    positions: HashMap<DecisionId, usize>,
}

impl Order {
    fn push(&mut self, id: DecisionId) {
        self.positions.insert(id.clone(), self.ids.len());
        self.ids.push(id);
    }
}

impl Decisions {
    fn order(&self, current: bool) -> &Order {
        if current {
            &self.all
        } else {
            &self.permissions
        }
    }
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
        self.decision_order(true).to_vec()
    }

    pub(crate) fn decision_order(&self, current: bool) -> &[DecisionId] {
        &self.decisions().order(current).ids
    }

    pub(crate) fn decision_position(&self, current: bool, id: &DecisionId) -> Option<usize> {
        self.decisions().order(current).positions.get(id).copied()
    }

    pub(crate) fn permission_revision(&self) -> Option<avcode_events::Seq> {
        self.permission_revision
    }

    #[cfg(feature = "snapshots")]
    pub(crate) fn decision_records_inspected(&self) -> usize {
        self.decision_records_inspected.get()
    }

    pub(super) fn decisions(&self) -> &Decisions {
        self.decisions.get_or_init(|| {
            let mut result = Decisions::default();
            for &index in self.pending.union(&self.questions.pending) {
                #[cfg(feature = "snapshots")]
                self.decision_records_inspected
                    .set(self.decision_records_inspected.get() + 1);
                match &self.items[index] {
                    Item::Permission {
                        id, grant, options, ..
                    } => {
                        if let Some(grant) = grant
                            && options.iter().any(|option| {
                                option.kind == avcode_events::PermissionOptionKind::AllowOnce
                            })
                        {
                            *result.grants.entry(grant.clone()).or_default() += 1;
                        }
                        let id = DecisionId::Permission(id.clone());
                        result.permissions.push(id.clone());
                        result.all.push(id);
                    }
                    Item::Question { id, .. } => {
                        result.all.push(DecisionId::Question(id.clone()));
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

    pub(crate) fn question_resolved(&self, id: &QuestionId) -> bool {
        self.questions.orphaned.contains_key(id)
            || (self.questions.rows.contains_key(id) && self.pending_question(id).is_none())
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
        let copied = crate::thread_markdown::thread("Review", thread.items());
        assert!(!copied.contains("example"));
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
