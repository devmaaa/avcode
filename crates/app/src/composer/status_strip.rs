//! The one strip above the composer that says what the turn is doing:
//! the state word in its tone with a mark, a quiet detail, then compact
//! controls on the right.

use gpui_kit::component::h_flex;
use gpui_kit::*;

use crate::theme::scale::{control, icon, space, typography};
use crate::theme::tokens::{Palette, StateKind};

/// What the strip says.
pub(crate) struct Strip {
    pub(crate) state: StateKind,
    pub(crate) word: SharedString,
    /// How long the turn has run, right after the word.
    pub(crate) elapsed: Option<SharedString>,
    /// What it is doing now; truncated to the space left.
    pub(crate) detail: Option<SharedString>,
    /// A mark other than the state's own, such as the pause of a turn that
    /// waits for the person.
    pub(crate) mark: Option<&'static str>,
}

/// The mark for each state of the strip.
const fn mark(state: StateKind) -> &'static str {
    match state {
        StateKind::Working => "icons/loader-circle.svg",
        StateKind::Attention => "icons/triangle-alert.svg",
        StateKind::Success => "icons/circle-check.svg",
        StateKind::Failure => "icons/circle-x.svg",
        StateKind::Neutral => "icons/circle-check.svg",
    }
}

/// The strip's frame: mark, word and detail; the caller adds controls.
pub(crate) fn render(strip: Strip, cx: &App) -> Div {
    let palette = Palette::of(cx);
    let tone = palette.state.tone(strip.state);
    let (mark_color, word_color) = if strip.state == StateKind::Neutral {
        (palette.text.muted, palette.text.secondary)
    } else {
        (tone.mark, tone.foreground)
    };
    h_flex()
        .w_full()
        .min_w_0()
        .min_h(control::BUTTON_SM)
        .gap(space::SM)
        .text_size(typography::SMALL.size)
        .line_height(typography::SMALL.line_height)
        .child(
            svg()
                .path(strip.mark.unwrap_or_else(|| mark(strip.state)))
                .size(icon::XS)
                .flex_none()
                .text_color(mark_color),
        )
        .child(
            div()
                .flex_none()
                .font_weight(FontWeight::MEDIUM)
                .text_color(word_color)
                .child(strip.word),
        )
        .children(strip.elapsed.map(|elapsed| {
            div()
                .flex_none()
                .text_color(palette.text.muted)
                .child(elapsed)
        }))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(palette.text.muted)
                .children(strip.detail),
        )
}
