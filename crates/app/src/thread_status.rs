use avcode_events::{PlanEntry, PlanEntryStatus, StopReason, SubagentStatus, Usage};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{App, Div, ParentElement as _, SharedString, Styled as _, div, svg};

use crate::conversation::note;
use crate::theme::scale::{self, column, space, typography};
use crate::theme::tokens::{Palette, StateKind};

pub(crate) const SESSION_RESET: &str =
    "The harness session was replaced. The harness may remember a different conversation history.";

pub(crate) fn usage(usage: &Usage) -> String {
    let mut figures = Vec::new();
    if let Some(input) = usage.input_tokens {
        figures.push(format!("{input} in"));
    }
    if let Some(output) = usage.output_tokens {
        figures.push(format!("{output} out"));
    }
    match (usage.context_used, usage.context_size) {
        (Some(used), Some(size)) => figures.push(format!("{used} / {size} context")),
        (Some(used), None) => figures.push(format!("{used} context")),
        (None, Some(size)) => figures.push(format!("{size} context limit")),
        (None, None) => {}
    }
    figures.join(" · ")
}

pub(crate) fn plan(steps: &[PlanEntry], cx: &App) -> Div {
    let palette = Palette::of(cx);
    v_flex()
        .pl(column::NOTE_INDENT)
        .pb(space::XS)
        .gap(space::XXS)
        .children(steps.iter().map(|step| {
            let (icon, color, text) = match step.status {
                PlanEntryStatus::Completed => (
                    "icons/circle-check.svg",
                    palette.state.success.mark,
                    palette.text.muted,
                ),
                PlanEntryStatus::InProgress => (
                    "icons/loader-circle.svg",
                    palette.state.working.mark,
                    palette.text.primary,
                ),
                _ => ("icons/dash.svg", palette.text.muted, palette.text.secondary),
            };
            h_flex()
                .items_start()
                .gap(space::SM)
                .text_size(typography::LABEL.size)
                .line_height(typography::LABEL.line_height)
                .child(
                    div()
                        .flex_none()
                        .h(typography::LABEL.line_height)
                        .flex()
                        .items_center()
                        .child(svg().path(icon).size(scale::icon::XS).text_color(color)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(text)
                        .child(step.content.clone()),
                )
        }))
}

/// The icon and tone of a turn's end.
pub(crate) const fn end_kind(reason: StopReason, error: bool) -> note::Kind {
    match reason {
        StopReason::Failed | StopReason::Refusal => {
            note::Kind::new("icons/circle-x.svg", StateKind::Failure)
        }
        _ if error => note::Kind::new("icons/circle-x.svg", StateKind::Failure),
        StopReason::Cancelled
        | StopReason::Interrupted
        | StopReason::MaxTokens
        | StopReason::MaxTurnRequests => {
            note::Kind::new("icons/circle-pause.svg", StateKind::Attention)
        }
        _ => note::Kind::new("icons/circle-check.svg", StateKind::Neutral),
    }
}

pub(crate) fn end(reason: StopReason, detail: Option<&str>, cx: &App) -> Div {
    note::titled(
        end_kind(reason, false),
        end_label(reason),
        detail.map(|text| SharedString::from(text.to_owned())),
        cx,
    )
}

pub(crate) fn end_label(reason: StopReason) -> &'static str {
    match reason {
        StopReason::Completed => "Turn completed",
        StopReason::Cancelled => "Turn cancelled",
        StopReason::Interrupted => "Turn interrupted",
        StopReason::Failed => "Turn failed",
        StopReason::MaxTokens => "Token limit reached",
        StopReason::MaxTurnRequests => "Request limit reached",
        StopReason::Refusal => "The harness declined to continue",
        _ => "Turn ended",
    }
}

pub(crate) fn subagent_label(status: SubagentStatus) -> &'static str {
    match status {
        SubagentStatus::Started => "Started",
        SubagentStatus::Running => "In progress",
        SubagentStatus::Completed => "Completed",
        SubagentStatus::Failed => "Failed",
        _ => "Unknown",
    }
}
