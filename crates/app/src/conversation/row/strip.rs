//! A closed group of tool calls, drawn as the design's tool strip
//! (`.tool-strip`): one rounded line on the soft paper with a hairline ring,
//! the terminal mark and the group's summary in monospace. It opens in place
//! to the calls it holds; the summary is the app's own.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::*;

use crate::surface::press::{Face, Look, Press};
use crate::surface::texture_button;
use crate::theme::motion;
use crate::theme::scale::{icon, typography};
use crate::theme::tokens::Palette;

/// The space between a reply and the strip under it (9px).
pub(super) const ABOVE: Pixels = px(9.);
/// The strip: padding 8 and 11, gap 8, radius 10.
const PAD_Y: Pixels = px(8.);
const PAD_X: Pixels = px(11.);
const GAP: Pixels = px(8.);
const RADIUS: Pixels = px(10.);
/// Its hairline ring (1px).
const RING: Pixels = px(1.);

/// Draw the closed strip on the shared press: the soft paper in its
/// hairline ring at rest, the hover fill under the pointer (the
/// prototype's rule for every quiet control), a row's sink when pressed.
pub(super) fn pressed(id: impl Into<ElementId>, button: Button, cx: &App) -> Press<Button> {
    let palette = Palette::of(cx);
    let ring = vec![BoxShadow {
        color: palette.surface.edge.into(),
        offset: Point::default(),
        blur_radius: Pixels::ZERO,
        spread_radius: RING,
        inset: false,
    }];
    let rest = Face::fill(palette.surface.paper_soft).shadow(ring.clone());
    let hover = Face::fill(palette.control.hover)
        .shadow(ring)
        .ink(palette.text.primary);
    let look = Look::new(rest, hover, motion::ROW_SINK);
    texture_button::adopt_look(id, button, look, motion::ROW, RADIUS, cx)
}

pub(super) fn closed(button: Button, label: String, cx: &App) -> Button {
    let palette = Palette::of(cx);
    button
        .ghost()
        .w_full()
        .h_auto()
        .justify_start()
        .py(PAD_Y)
        .px(PAD_X)
        .gap(GAP)
        .rounded(RADIUS)
        .aria_expanded(false)
        .child(
            svg()
                .path("icons/terminal.svg")
                .size(icon::XS)
                .flex_none()
                .text_color(palette.text.muted),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_align(TextAlign::Left)
                .font_family(cx.theme().mono_font_family.clone())
                .text_size(typography::CODE_SMALL.size)
                .line_height(typography::CAPTION.line_height)
                .font_weight(FontWeight::NORMAL)
                .text_color(palette.text.muted)
                .child(label),
        )
}
