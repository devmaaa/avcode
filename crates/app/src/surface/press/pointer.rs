//! What a pressable control remembers between frames: whether the pointer
//! is over it, whether it is held down, when a key pressed it, and where
//! each state's fade has come to.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

use gpui_kit::*;

use crate::theme::motion::{self, Tween};

/// The pointer and keyboard state, shared with the window's listeners.
#[derive(Default)]
pub(crate) struct Pointer {
    pub(super) hovered: Cell<bool>,
    pub(super) down: Cell<bool>,
    key: Cell<Option<Instant>>,
}

impl Pointer {
    /// A key press (Return or Space on the focused control) shows the
    /// pressed look for one press's time, since the key's release may
    /// reach another control.
    pub(super) fn key_held(&self, now: Instant) -> bool {
        self.key
            .get()
            .is_some_and(|at| now.saturating_duration_since(at) < motion::PRESS)
    }
}

/// The element state of a press.
pub(super) struct Memory {
    pub(super) pointer: Rc<Pointer>,
    pub(super) hover: Tween,
    pub(super) press: Tween,
    pub(super) shown: Tween,
}

impl Memory {
    pub(super) fn new(now: Instant) -> Self {
        Self {
            pointer: Rc::default(),
            hover: Tween::rest(0., now),
            press: Tween::rest(0., now),
            shown: Tween::rest(0., now),
        }
    }
}

/// Listen for the pointer entering, leaving, pressing and releasing over
/// `hitbox`, and for Return or Space while focus is inside the control.
/// Each change asks the view to draw again; nothing here acts on a click.
pub(super) fn listen(hitbox: Hitbox, pointer: Rc<Pointer>, window: &mut Window) {
    let view = window.current_view();
    // The first frame under a pointer that has not moved.
    let hovered = hitbox.is_hovered(window);
    if hovered != pointer.hovered.get() {
        pointer.hovered.set(hovered);
        window.on_next_frame(move |_, cx| cx.notify(view));
    }
    let moved = pointer.clone();
    let over = hitbox.clone();
    window.on_mouse_event(move |_: &MouseMoveEvent, phase, window, cx| {
        let hovered = over.is_hovered(window);
        if phase == DispatchPhase::Bubble && hovered != moved.hovered.get() {
            moved.hovered.set(hovered);
            cx.notify(view);
        }
    });
    let pressed = pointer.clone();
    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture
            && event.button == MouseButton::Left
            && hitbox.is_hovered(window)
        {
            pressed.down.set(true);
            cx.notify(view);
        }
    });
    let released = pointer.clone();
    window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
        if phase == DispatchPhase::Capture && released.down.replace(false) {
            cx.notify(view);
        }
    });
    window.on_key_event(move |event: &KeyDownEvent, phase, _, cx| {
        let keystroke = &event.keystroke;
        let plain = !keystroke.modifiers.modified();
        if phase == DispatchPhase::Capture
            && plain
            && !event.is_held
            && matches!(keystroke.key.as_str(), "enter" | "space")
        {
            pointer.key.set(Some(cx.background_executor().now()));
            cx.notify(view);
        }
    });
}
