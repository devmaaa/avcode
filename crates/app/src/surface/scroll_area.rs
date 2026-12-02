//! A short list that scrolls inside its box: a shelf's rows, the directory
//! navigator, the Settings body. The scrollbar floats over the rows'
//! right edge in the app's quiet ink, so the rows never move to make room
//! for it, and it stays in view while the list is taller than its box, so
//! a cut row reads as "more below".

use gpui_kit::component::scroll::{Scrollbar, ScrollbarMode};
use gpui_kit::*;

use crate::theme::scale::radius;
use crate::theme::tokens::Palette;

/// The thumb: 5 wide, 3 in from the edge.
const THUMB: Pixels = px(5.);
const THUMB_INSET: Pixels = px(3.);
const THUMB_MIN: Pixels = px(18.);

/// Makes `list` scroll inside its box under `handle`. The caller gives the
/// returned box its size (a height, `flex_1`, or a `max_h` on `list`).
pub(crate) fn scroll_area<E>(list: E, handle: &ScrollHandle, cx: &App) -> Div
where
    E: StatefulInteractiveElement + Styled + IntoElement + 'static,
{
    div()
        .relative()
        .min_h_0()
        .child(list.track_scroll(handle).overflow_y_scroll().size_full())
        .child(
            div()
                .absolute()
                .inset_0()
                .child(vertical_scrollbar(handle, cx)),
        )
}

/// The quiet vertical scrollbar while the measured content overflows its box.
pub(crate) fn vertical_scrollbar<H>(handle: &H, cx: &App) -> Scrollbar
where
    H: base::ScrollbarHandle + Clone,
{
    let palette = Palette::of(cx);
    let ink = palette.text.primary;
    let rest = ink.alpha(if palette.dark { 0.22 } else { 0.2 });
    let held = ink.alpha(if palette.dark { 0.36 } else { 0.34 });
    Scrollbar::vertical(handle)
        .viewport_from_layout()
        .mode(ScrollbarMode::Always)
        .styles(move |styles| {
            styles
                .track(|track| {
                    track
                        .bg(transparent_black())
                        .width(THUMB + THUMB_INSET * 2.)
                })
                .thumb(|thumb| {
                    thumb
                        .bg(rest)
                        .width(THUMB)
                        .inset(THUMB_INSET)
                        .radius(radius::PILL)
                        .min_length(THUMB_MIN)
                })
                .thumb_hover(|thumb| thumb.bg(held))
                .thumb_active(|thumb| thumb.bg(held))
        })
}
