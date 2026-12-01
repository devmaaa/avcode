//! Shared alignment for banners and notices with compact actions.

use gpui_kit::component::h_flex;
use gpui_kit::*;

use crate::theme::scale::{control, space};

/// Reserve enough room to read the message when its actions sit beside it.
/// The action group moves below as a unit when that room runs out.
pub(crate) fn banner(
    message: impl IntoElement,
    actions: impl IntoIterator<Item = AnyElement>,
) -> Div {
    h_flex()
        .w_full()
        .flex_wrap()
        .items_center()
        .gap(space::SM)
        .child(
            div()
                .flex_grow_1()
                .flex_basis(control::BANNER_TEXT_MIN)
                .min_w_0()
                .child(message),
        )
        .child(
            h_flex()
                .flex_none()
                .max_w_full()
                .ml_auto()
                .flex_wrap()
                .justify_end()
                .gap(space::XS)
                .children(actions),
        )
}
