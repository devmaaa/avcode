use avcode_events::{QuestionOutcome, QuestionRequest};
use gpui_kit::component::v_flex;
use gpui_kit::*;

use crate::composer::reviewed_value;
use crate::conversation::{disclosure, note};
use crate::permission::{value::ValueLine, visible_controls};
use crate::theme::{scale::column, tokens::StateKind};
use crate::thread::questions::{answer_values, outcome_label};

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
            let detail = answers(
                (self.index, outcome),
                request.questions.first().map(|first| first.key.as_str()),
                cx,
            );
            return note::titled_with(
                note::Kind::new("icons/circle-check.svg", StateKind::Neutral),
                format!("{word} · {}", visible_controls(question)),
                detail,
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
                        note::titled_with(
                            note::Kind::new("icons/circle-check.svg", StateKind::Neutral),
                            visible_controls(&question.text).into_owned(),
                            answers((self.index, outcome), Some(&question.key), cx),
                            cx,
                        )
                    }))
            }))
            .into_any_element()
    }
}

/// The answer's values, each its own exact value: a selected label is the
/// answer verbatim, in the same spelling as the options.
fn answers(
    (row, outcome): (usize, &QuestionOutcome),
    key: Option<&str>,
    cx: &App,
) -> Option<AnyElement> {
    // Every marked code point is spelled out on this row: it has no note.
    let values = answer_values(outcome, key)?;
    let no_glyph = crate::composer::glyph_coverage::undrawable(values.iter().copied(), cx);
    let values = ValueLine::answers(values, &no_glyph);
    Some(
        note::detail(cx)
            .child(reviewed_value::list(
                &format!("answer-{row}-{}", key.unwrap_or_default()),
                &values,
                cx,
            ))
            .into_any_element(),
    )
}
