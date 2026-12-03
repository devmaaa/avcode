//! Pointer capture for selection in the review's visible rows.

use gpui_kit::*;

use super::Review;

pub(super) fn bind(review: &Review, hitbox: &Hitbox, window: &mut Window, cx: &App) {
    window.set_cursor_style(CursorStyle::IBeam, hitbox);
    let area = hitbox.clone();
    let paint = review.paint.clone();
    let state = review.scroll.selection.clone();
    let focus = review.scroll.focus(cx);
    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
        if !phase.bubble() || event.button != MouseButton::Left || !area.is_hovered(window) {
            return;
        }
        if let Some(offset) = paint.offset_at(event.position) {
            let mut selection = state.borrow_mut();
            selection.anchor = offset;
            selection.head = offset;
            selection.pointer = Some(event.position);
            selection.copy_limited = false;
            focus.focus(window, cx);
            window.refresh();
            cx.stop_propagation();
        }
    });

    let paint = review.paint.clone();
    let state = review.scroll.selection.clone();
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
        let mut selection = state.borrow_mut();
        if phase.capture() && selection.pointer.is_some() {
            selection.pointer = event.dragging().then_some(event.position);
            if event.dragging()
                && let Some(offset) = paint.offset_at(event.position)
            {
                selection.head = offset;
            }
            window.refresh();
            cx.stop_propagation();
        }
    });

    let paint = review.paint.clone();
    let state = review.scroll.selection.clone();
    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
        if !phase.capture() || event.button != MouseButton::Left {
            return;
        }
        let mut selection = state.borrow_mut();
        if selection.pointer.take().is_some() {
            if let Some(offset) = paint.offset_at(event.position) {
                selection.head = offset;
            }
            window.refresh();
            cx.stop_propagation();
        }
    });
}
