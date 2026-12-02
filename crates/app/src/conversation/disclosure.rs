//! The one disclosure line of the conversation: a tool call, a folded group
//! of activity, reasoning and a plan all open and close the same way.

use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::*;

use crate::surface::press::{Press, looks};
use crate::surface::texture_button;
use crate::theme::motion;
use crate::theme::scale::{control, icon, radius, space, typography};
use crate::theme::tokens::Palette;

/// The chevron that says whether a disclosure is open.
pub(crate) const fn chevron(open: bool) -> &'static str {
    if open {
        "icons/chevron-down.svg"
    } else {
        "icons/chevron-right.svg"
    }
}

/// Dress `button` as a disclosure line: chevron, an optional kind icon (see
/// [`mark`]) and the label. The caller adds trailing marks with `.child`.
pub(crate) fn line(
    button: Button,
    open: bool,
    kind: Option<Svg>,
    label: impl Into<SharedString>,
    cx: &App,
) -> Button {
    let palette = Palette::of(cx);
    button
        .ghost()
        .small()
        .justify_start()
        .max_w_full()
        .min_w_0()
        .h_auto()
        .min_h(control::BUTTON_SM)
        .py(space::XXS)
        .gap(space::SM)
        .aria_expanded(open)
        .child(mark(chevron(open), palette.text.muted))
        .children(kind)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .whitespace_normal()
                .text_align(TextAlign::Left)
                .text_size(typography::LABEL.size)
                .line_height(typography::LABEL.line_height)
                .font_weight(FontWeight::NORMAL)
                .text_color(palette.text.secondary)
                .child(label.into()),
        )
}

/// Draw a disclosure line (or a "Show more" under folded text) on the
/// shared press as a row: no fill at rest, the hover fill fading in under
/// the pointer, a row's sink when pressed, the focus ring for keyboard
/// focus only.
pub(crate) fn pressed(id: impl Into<ElementId>, button: Button, cx: &App) -> Press<Button> {
    let palette = Palette::of(cx);
    texture_button::adopt_look(
        id,
        button,
        looks::row(palette, palette.text.secondary),
        motion::ROW,
        radius::SM,
        cx,
    )
}

/// A small icon that sits on the first line of a label.
pub(crate) fn mark(path: &'static str, color: Rgba) -> Svg {
    svg()
        .path(path)
        .size(icon::XS)
        .flex_none()
        .text_color(color)
}
