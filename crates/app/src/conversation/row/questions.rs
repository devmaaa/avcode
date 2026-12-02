use avcode_events::{QuestionOutcome, QuestionRequest};
use gpui_kit::component::v_flex;
use gpui_kit::*;

use crate::conversation::{disclosure, note};
use crate::permission::visible_controls;
use crate::theme::{scale::column, tokens::StateKind};
use crate::thread::questions::{answer_text, outcome_label};

use super::Row;

impl Row<'_> {
    pub(super) fn question(
        &self,
        request: &QuestionRequest,
        outcome: Option<&QuestionOutcome>,
        expanded: bool,
        cx: &App,
    ) -> AnyElement {
        let Some(outcome) = outcome else {
            return div().into_any_element();
        };
        let question = request
            .questions
            .first()
            .map_or("Question", |first| &first.text);
        let word = outcome_label(outcome);
        if request.questions.len() == 1 {
            let detail = answer_text(
                outcome,
                request.questions.first().map(|first| first.key.as_str()),
            );
            return note::titled(
                note::Kind::new("icons/circle-check.svg", StateKind::Neutral),
                format!("{word} · {}", visible_controls(question)),
                detail.map(SharedString::from),
                cx,
            )
            .into_any_element();
        }
        let heading = disclosure::line(
            self.disclosure(),
            expanded,
            None,
            format!(
                "{word} · {} · {} questions",
                visible_controls(question),
                request.questions.len()
            ),
            cx,
        );
        v_flex()
            .child(disclosure::pressed(("disclose", self.index), heading, cx))
            .children(expanded.then(|| {
                v_flex()
                    .pl(column::NOTE_INDENT)
                    .children(request.questions.iter().map(|question| {
                        note::titled(
                            note::Kind::new("icons/circle-check.svg", StateKind::Neutral),
                            visible_controls(&question.text).into_owned(),
                            answer_text(outcome, Some(&question.key)).map(SharedString::from),
                            cx,
                        )
                    }))
            }))
            .into_any_element()
    }
}
