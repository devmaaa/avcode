//! A scroll area inside the conversation that keeps the wheel while it can
//! move and hands it to the conversation only at its ends.
//!
//! The component library's scroll areas move their own offset and let the
//! event bubble on, so the conversation list under them moved too. The area's
//! own scroll listener runs before any listener added to the same element, and
//! after one added to its content, so the content notes the offset before the
//! wheel and the area compares after it: a change means the area used the
//! wheel and the event stops there.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::*;

/// Make `area` (an element with an id and `overflow_scroll`) keep the wheel
/// while it can move; `content` is what it scrolls.
pub(crate) fn contain(
    area: Stateful<Div>,
    key: impl Into<ElementId>,
    content: impl IntoElement,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let handle = window
        .use_keyed_state(key, cx, |_, _| ScrollHandle::new())
        .read(cx)
        .clone();
    with_handle(area, handle, content)
}

pub(crate) fn with_handle(
    area: Stateful<Div>,
    handle: ScrollHandle,
    content: impl IntoElement,
) -> Stateful<Div> {
    let before = Rc::new(Cell::new(None));
    let noted = before.clone();
    let after = handle.clone();
    area.track_scroll(&handle)
        .on_scroll(move |_, _, cx| {
            if noted.take().is_some_and(|offset| offset != after.offset()) {
                cx.stop_propagation();
            }
        })
        .child(
            div()
                .on_scroll(move |_, _, _| before.set(Some(handle.offset())))
                .child(content),
        )
}
