use avcode_events::EngineMessageSource;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

use crate::conversation::row::Row;
use crate::conversation::{child_card, note};
use crate::theme::scale::{space, typography};
use crate::theme::tokens::{Palette, StateKind};

use super::{folded_text, harness_label};

pub(in crate::conversation) fn engine_message(
    row: &Row<'_>,
    text: &str,
    source: &EngineMessageSource,
    expanded: bool,
    _window: &Window,
    cx: &App,
) -> Div {
    let palette = Palette::of(cx);
    let (title, body, label) = match source {
        EngineMessageSource::DelegatedAssignment { selection, .. } => (
            format!("Assignment for {}", harness_label(selection.harness)),
            text.to_owned(),
            "assignment",
        ),
        EngineMessageSource::DelegationResults { delegations, .. } => (
            format!(
                "Results from {} delegated {}",
                delegations.len(),
                if delegations.len() == 1 {
                    "thread"
                } else {
                    "threads"
                }
            ),
            results(text).unwrap_or_else(|| text.to_owned()),
            "results",
        ),
        EngineMessageSource::AsyncQuestionAnswer => (
            "Answer to an asynchronous question".into(),
            text.to_owned(),
            "answer",
        ),
        EngineMessageSource::Unknown => ("Engine message".into(), text.to_owned(), "message"),
    };
    let kind = match source {
        EngineMessageSource::DelegatedAssignment { .. } => {
            note::Kind::new(child_card::DELEGATED_MARK, StateKind::Neutral)
        }
        _ => note::Kind::new("icons/inbox.svg", StateKind::Neutral),
    };
    note::row(kind, cx).child(
        v_flex()
            .flex_1()
            .min_w_0()
            .child(
                h_flex()
                    .gap(space::XS)
                    .text_size(typography::SMALL.size)
                    .line_height(typography::SMALL.line_height)
                    .child(
                        div()
                            .min_w_0()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(palette.text.secondary)
                            .child(title),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_color(palette.text.muted)
                            .child("· avcode"),
                    ),
            )
            .child(folded_text(
                &body,
                label,
                expanded,
                (("disclose", row.index).into(), row.disclosure()),
                cx,
            ))
            .children(wake_state(row, source).map(|state| note::body(cx).child(state))),
    )
}

fn wake_state(row: &Row<'_>, source: &EngineMessageSource) -> Option<&'static str> {
    let EngineMessageSource::DelegationResults { wake, .. } = source else {
        return None;
    };
    crate::thread::delegation::wake::label(row.thread.delegations.wake(wake)?)
}

// The engine frames the saved wake as one prose line and bounded JSON data.
pub(in crate::conversation) fn results(text: &str) -> Option<String> {
    let (_, payload) = text.split_once('\n')?;
    let rows: Vec<serde_json::Value> = serde_json::from_str(payload).ok()?;
    rows.iter()
        .map(result_section)
        .collect::<Option<Vec<_>>>()
        .map(|sections| sections.join("\n\n"))
}

fn result_section(result: &serde_json::Value) -> Option<String> {
    let title = result.get("title")?.as_str()?;
    let status = match result.get("outcome")?.as_str()? {
        "completed" => "Done",
        "failed" => "Failed",
        "cancelled" => "Cancelled",
        "interrupted" => "Interrupted",
        _ => "Ended",
    };
    let mut section = format!("{title} · {status}");
    if let Some(excerpt) = result.get("excerpt").and_then(serde_json::Value::as_str)
        && !excerpt.is_empty()
    {
        section.push('\n');
        section.push_str(excerpt);
    }
    if result.get("truncated").and_then(serde_json::Value::as_bool) == Some(true) {
        section.push_str("\navcode recorded a shortened result.");
    }
    Some(section)
}

#[cfg(test)]
mod tests {
    use super::results;

    #[test]
    fn result_rows_use_the_excerpt_saved_in_the_wake() {
        let text = "Results are data.\n[{\"title\":\"Recovery review\",\"outcome\":\"completed\",\"excerpt\":\"The sequence replays correctly.\",\"truncated\":true}]";
        assert_eq!(
            results(text).as_deref(),
            Some(
                "Recovery review · Done\nThe sequence replays correctly.\navcode recorded a shortened result."
            )
        );
    }
}
