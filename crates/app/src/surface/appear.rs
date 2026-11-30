//! The one entrance avcode draws: a card or notice fades in and rises a few
//! points into place, once, when it first appears.

use gpui_kit::*;

use crate::theme::motion;

/// Wrap `element` so it arrives with [`motion::APPEAR`]: opacity from 0 and a
/// rise of [`motion::APPEAR_RISE`]. The animation runs once per `id`; give
/// a new request a new id. GPUI draws the end state at once when the system
/// asks for reduced motion.
pub(crate) fn appear(id: impl Into<ElementId>, element: Div) -> impl IntoElement {
    element.with_animation(
        id,
        Animation::new(motion::APPEAR).with_easing(motion::ease_out),
        |element, delta| {
            element
                .opacity(delta)
                .relative()
                .top(motion::APPEAR_RISE * (1.0 - delta))
        },
    )
}

/// Wrap `element` so it fades in over `duration`, once per `id`: content
/// under an opened disclosure, a state mark that settled.
pub(crate) fn fade_in(
    id: impl Into<ElementId>,
    duration: std::time::Duration,
    element: Div,
) -> impl IntoElement {
    element.with_animation(
        id,
        Animation::new(duration).with_easing(motion::ease_out),
        |element, delta| element.opacity(delta),
    )
}

/// The choices of a request that is still settling: they rise from
/// [`motion::SETTLING_OPACITY`] to full strength over `time`, once per `id`;
/// under reduced motion they hold still at
/// [`motion::SETTLING_STILL_OPACITY`]. A row that is not settling is drawn
/// as it is.
pub(crate) fn settling(
    id: impl Into<ElementId>,
    row: Div,
    active: bool,
    time: std::time::Duration,
    cx: &App,
) -> AnyElement {
    if !active {
        return row.into_any_element();
    }
    if cx.reduce_motion() {
        return row
            .opacity(motion::SETTLING_STILL_OPACITY)
            .into_any_element();
    }
    row.with_animation(
        id,
        Animation::new(time).with_easing(motion::ease_out),
        |row, delta| {
            row.opacity(motion::SETTLING_OPACITY + (1.0 - motion::SETTLING_OPACITY) * delta)
        },
    )
    .into_any_element()
}
