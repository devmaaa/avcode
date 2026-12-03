//! The small marks in a thread row: the status mark slot, the pin and the
//! missing-folder warning. Each mark has a tooltip with its word, so no state
//! is shown by colour alone.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::*;

use crate::sidebar_status::Status;
use crate::theme::scale::{icon, radius};
use crate::theme::tokens::{Palette, StateKind};

/// The fixed square at the start of a row. Idle leaves it empty so titles
/// stay aligned; a waiting request is the attention dot with its halo,
/// working is an ink ring, unread an ink dot, and the rarer states draw
/// their Lucide icon in the state's mark colour. Each mark has its word in a
/// tooltip, and each state its own shape.
pub(in crate::view) fn status_mark(status: Status, id: SharedString, cx: &App) -> AnyElement {
    let palette = Palette::of(cx);
    let slot = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(icon::SM);
    let mark = match status {
        Status::Idle => return slot.into_any_element(),
        Status::Waiting => crate::surface::attention_dot(cx).into_any_element(),
        Status::Unread => div()
            .size(UNREAD)
            .rounded(radius::PILL)
            .bg(palette.text.primary)
            .into_any_element(),
        Status::Working | Status::Stopping => {
            crate::conversation::delegation::mark::ring(palette).into_any_element()
        }
        _ => match status.icon() {
            Some(path) => svg()
                .path(path)
                .size(icon::XS)
                .flex_none()
                .text_color(palette.state.tone(status.state()).mark)
                .into_any_element(),
            None => return slot.into_any_element(),
        },
    };
    with_tooltip(slot.id(id), status.label().into())
        .child(mark)
        .into_any_element()
}

const UNREAD: Pixels = px(5.5);

/// The unread dot, after a delegated thread's title (its slot shows its
/// state).
pub(in crate::view) fn unread(cx: &App) -> impl IntoElement {
    with_tooltip(div().id("unread").flex_none(), "Unread".into()).child(
        div()
            .size(UNREAD)
            .rounded(radius::PILL)
            .bg(Palette::of(cx).text.primary),
    )
}

/// A pin before the time of a pinned thread.
pub(in crate::view) fn pin(id: SharedString, cx: &App) -> AnyElement {
    let palette = Palette::of(cx);
    with_tooltip(div().id(id).flex_none(), "Pinned".into())
        .child(
            svg()
                .path("icons/pin.svg")
                .size(icon::XS)
                .text_color(palette.text.muted),
        )
        .into_any_element()
}

/// The warning on a row or group whose working folder is gone; the words are
/// in its tooltip.
pub(in crate::view) fn missing_folder(id: SharedString, cx: &App) -> AnyElement {
    let palette = Palette::of(cx);
    with_tooltip(
        div().id(id).flex_none(),
        "Working folder missing. Restore it or choose another folder.".into(),
    )
    .child(
        svg()
            .path("icons/triangle-alert.svg")
            .size(icon::XS)
            .text_color(palette.state.tone(StateKind::Attention).mark),
    )
    .into_any_element()
}

fn with_tooltip(element: Stateful<Div>, text: SharedString) -> Stateful<Div> {
    element.tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx))
}
