//! Restarts the shared settling time after layout moves a permission control.

use std::{cell::Cell, rc::Rc, time::Instant};

use gpui_kit::{App, Bounds, Pixels, Window};

use crate::permission::allow_rule::Presented;

pub(in crate::view) type BoundsCell = Rc<Cell<Option<Bounds<Pixels>>>>;

pub(in crate::view) fn track(
    placement: BoundsCell,
    moved: impl Fn(Instant) -> bool + 'static,
) -> impl Fn(Vec<Bounds<Pixels>>, &mut Window, &mut App) + 'static {
    move |children, window, cx| {
        let bounds = children.first().copied();
        let previous = placement.replace(bounds);
        if previous.is_some() && previous != bounds && moved(cx.background_executor().now()) {
            window.request_animation_frame();
        }
    }
}

pub(in crate::view) fn restart(
    present: Option<Presented>,
    now: Instant,
    store: impl FnOnce(Presented),
) -> bool {
    let Some(before) = present else {
        return false;
    };
    let after = before.moved(now);
    if after == before {
        return false;
    }
    store(after);
    true
}
