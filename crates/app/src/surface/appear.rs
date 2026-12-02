//! The entrances avcode draws: a card or notice fades in and rises a few
//! points into place, once, when it first appears; a shelf rises off the
//! composer's edge; a dialog and its scrim fade in. Leaving is immediate, as in the prototype.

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

/// How a surface attached to the dock or laid over the window arrives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Entrance {
    /// A shelf rising off the composer's top edge (`shelfIn`: from 6
    /// points lower, faded out, over 150ms).
    Shelf,
    /// A dialog rising into place (`modalIn` over 160ms; GPUI cannot
    /// scale a subtree, so the prototype's 0.97 scale is left out).
    Dialog,
    /// A dialog's scrim fading in (`fadeIn`, 140ms).
    Scrim,
}

impl Entrance {
    fn timing(self) -> (std::time::Duration, Pixels) {
        match self {
            Self::Shelf => (motion::SHELF_IN, motion::APPEAR_RISE),
            Self::Dialog => (motion::MODAL_IN, motion::APPEAR_RISE),
            Self::Scrim => (motion::SCRIM_IN, px(0.)),
        }
    }
}

/// Wrap `element` so it arrives as `entrance` says, once per `id`: give
/// each opening its own id, or let the element leave the tree when it
/// closes. `element` must not be positioned by its `top` already.
pub(crate) fn enter<E: Styled + IntoElement + 'static>(
    id: impl Into<ElementId>,
    entrance: Entrance,
    element: E,
) -> impl IntoElement {
    let (duration, rise) = entrance.timing();
    element.with_animation(
        id,
        Animation::new(duration).with_easing(motion::ease_out),
        move |element, delta| {
            let element = element.opacity(delta);
            if rise == px(0.) {
                element
            } else {
                element.relative().top(rise * (1.0 - delta))
            }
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
