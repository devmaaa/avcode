//! The one mark of a delegated thread's state, drawn the same in the
//! sidebar and the Agents shelf (the Recessed Well says the state's word in
//! the same tone): [`CardState::mark`] decides it, this only draws it, with
//! the state's word in its tooltip.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::*;

use crate::theme::scale::{icon, radius};
use crate::theme::tokens::Palette;
use crate::thread::delegation::CardState;
use crate::thread::delegation::state::Shape;

const RING: Pixels = px(9.5);
const RING_STROKE: Pixels = px(1.5);

/// `state`'s mark in a slot the size of a row's mark, its word in the
/// tooltip.
pub(crate) fn mark(state: CardState, id: SharedString, cx: &App) -> AnyElement {
    let word: SharedString = state.label().into();
    div()
        .id(id)
        .aria_label(word.clone())
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(icon::SM)
        .tooltip(move |window, cx| Tooltip::new(word.clone()).build(window, cx))
        .child(glyph(state, cx))
        .test_support()
        .into_any_element()
}

/// The mark alone.
pub(crate) fn glyph(state: CardState, cx: &App) -> AnyElement {
    let palette = Palette::of(cx);
    let mark = state.mark();
    match mark.shape {
        Shape::Attention => crate::surface::attention_dot(cx).into_any_element(),
        Shape::Running => ring(palette).into_any_element(),
        Shape::Ended => div()
            .w(px(8.))
            .h(px(1.5))
            .rounded(radius::PILL)
            .bg(palette.text.muted)
            .into_any_element(),
        Shape::Icon(path) => svg()
            .path(path)
            .size(icon::XS)
            .flex_none()
            .text_color(palette.state.tone(mark.tone).mark)
            .into_any_element(),
    }
}

/// A thin ink ring with its top arc at full strength (`.dot-run`).
pub(crate) fn ring(palette: &Palette) -> Div {
    let ink = palette.text.primary;
    div()
        .relative()
        .size(RING)
        .rounded(radius::PILL)
        .border(RING_STROKE)
        .border_color(ink.alpha(0.22))
        .child(
            div()
                .absolute()
                .top(-RING_STROKE)
                .left(-RING_STROKE)
                .size(RING)
                .rounded(radius::PILL)
                .border_t(RING_STROKE)
                .border_color(ink),
        )
}
