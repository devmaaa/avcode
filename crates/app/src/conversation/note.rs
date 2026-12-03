//! Quiet one-line rows that avcode writes into a turn: permission history,
//! mode changes, turn ends and notices. A small icon carries the kind; the
//! text stays smaller and lighter than the agent's answer.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

use crate::theme::scale::{icon, space, typography};
use crate::theme::tokens::{Palette, StateKind};

/// What a note says about itself: its icon and the tone of the icon and of
/// its first words.
#[derive(Clone, Copy)]
pub(crate) struct Kind {
    pub(crate) icon: &'static str,
    pub(crate) state: StateKind,
}

impl Kind {
    pub(crate) const fn new(icon: &'static str, state: StateKind) -> Self {
        Self { icon, state }
    }
}

/// One quiet line: icon, then the text in muted small type.
pub(crate) fn line(kind: Kind, text: impl Into<SharedString>, cx: &App) -> Div {
    row(kind, cx).child(body(cx).child(text.into()))
}

/// A note whose first words carry the state, then a quieter detail.
pub(crate) fn titled(
    kind: Kind,
    title: impl Into<SharedString>,
    detail: Option<SharedString>,
    cx: &App,
) -> Div {
    let detail = detail.map(|detail| body(cx).child(detail).into_any_element());
    titled_with(kind, title, detail, cx)
}

/// `titled` with a detail element of its own, such as exact values.
pub(crate) fn titled_with(
    kind: Kind,
    title: impl Into<SharedString>,
    detail: Option<AnyElement>,
    cx: &App,
) -> Div {
    let palette = Palette::of(cx);
    let tone = palette.state.tone(kind.state);
    let title_color = if kind.state == StateKind::Neutral {
        palette.text.secondary
    } else {
        tone.foreground
    };
    row(kind, cx).child(
        v_flex()
            .flex_1()
            .min_w_0()
            .child(
                body(cx)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(title_color)
                    .child(title.into()),
            )
            .children(detail),
    )
}

/// The text style of a note's detail, for a detail element of its own.
pub(crate) fn detail(cx: &App) -> Div {
    body(cx)
}

/// The row frame: the icon on the first line, content beside it.
pub(crate) fn row(kind: Kind, cx: &App) -> Div {
    let palette = Palette::of(cx);
    let tone = palette.state.tone(kind.state);
    let color = if kind.state == StateKind::Neutral {
        palette.text.muted
    } else {
        tone.mark
    };
    h_flex()
        .w_full()
        .min_w_0()
        .items_start()
        .gap(space::SM)
        .child(
            // Centre the icon on the first line of small type.
            div()
                .flex_none()
                .h(typography::SMALL.line_height)
                .flex()
                .items_center()
                .child(svg().path(kind.icon).size(icon::XS).text_color(color)),
        )
}

/// The note's text style.
pub(crate) fn body(cx: &App) -> Div {
    div()
        .min_w_0()
        .whitespace_normal()
        .text_size(typography::SMALL.size)
        .line_height(typography::SMALL.line_height)
        .text_color(Palette::of(cx).text.muted)
}
