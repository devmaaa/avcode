//! The amber attention dot: a waiting request in the sidebar, a deck
//! card's header, its peek strip and the tucked bar. Its halo gives it a shape of its
//! own beside the plain unread dot; its word is always beside or in the
//! tooltip.

use gpui_kit::*;

use crate::theme::tokens::Palette;

const ATTENTION: Pixels = px(6.5);
const HALO: Pixels = px(2.5);

/// The amber attention dot with its soft halo (`.dot-attn`). The halo is a
/// circle of its own behind the dot: a spread shadow keeps the dot's corner
/// radius and reads as a rounded square at this size.
pub(crate) fn attention_dot(cx: &App) -> Div {
    let palette = Palette::of(cx);
    let mark = palette.state.attention.mark;
    let halo = ATTENTION + HALO * 2.;
    div()
        .flex_none()
        .size(halo)
        .m(-HALO)
        .rounded(halo / 2.)
        .bg(mark.alpha(if palette.dark { 0.24 } else { 0.18 }))
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .flex_none()
                .size(ATTENTION)
                .rounded(ATTENTION / 2.)
                .bg(mark),
        )
}
