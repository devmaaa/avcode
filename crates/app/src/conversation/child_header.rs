//! The strip above a child's conversation, shared by an opened native
//! subagent timeline and a delegated thread: the way back, where the child
//! comes from, and its state.

use gpui_kit::component::button::Button;
use gpui_kit::component::{Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::*;

use crate::surface::press::Press;
use crate::surface::texture_button::{self, Dress, Scale, Tone};
use crate::theme::scale::{border, column, control, icon, radius, space, typography};
use crate::theme::tokens::Palette;

/// The strip: full width with a hairline under it, its lines in the
/// conversation column.
#[derive(IntoElement)]
pub(crate) struct Strip {
    lines: Vec<AnyElement>,
}

impl Strip {
    pub(crate) fn new(lines: impl IntoIterator<Item = AnyElement>) -> Self {
        Self {
            lines: lines.into_iter().collect(),
        }
    }
}

impl RenderOnce for Strip {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = Palette::of(cx);
        div()
            .flex_none()
            .w_full()
            .border_b(border::hairline(window.scale_factor()))
            .border_color(palette.surface.divider)
            .child(
                v_flex()
                    .w_full()
                    .max_w(column::WIDTH)
                    .mx_auto()
                    .px(column::GUTTER)
                    .py(space::SM)
                    .gap(space::XXS)
                    .children(self.lines),
            )
    }
}

/// The first line of the strip: the back control, then the rest.
pub(crate) fn line() -> Div {
    h_flex()
        .w_full()
        .min_w_0()
        .min_h(control::BUTTON_SM)
        .gap(space::SM)
}

/// The way back to the owner, as a quiet button with an arrow, dimmed
/// while there is nowhere to go back to.
pub(crate) fn back(
    id: impl Into<ElementId>,
    button: Button,
    unavailable: bool,
    cx: &App,
) -> Press<Button> {
    let button = button
        .small()
        .flex_none()
        .min_h(control::MIN_HIT_AREA)
        .icon(Icon::default().path("icons/arrow-left.svg"));
    let dress = Dress::new(Tone::Ghost, Scale::Small).unavailable(unavailable);
    texture_button::adopt_dressed(id, button, dress, radius::SM, cx)
}

/// "Native subagent of …" or "Delegated by …": the kind in muted type, the
/// owner in secondary type.
pub(crate) fn origin(kind: &'static str, owner: impl Into<SharedString>, cx: &App) -> Div {
    let palette = Palette::of(cx);
    h_flex()
        .min_w_0()
        .gap(space::XS)
        .text_size(typography::SMALL.size)
        .line_height(typography::SMALL.line_height)
        .child(div().flex_none().text_color(palette.text.muted).child(kind))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_color(palette.text.secondary)
                .child(owner.into()),
        )
}

/// The child's own title, with its kind mark.
pub(crate) fn title(mark: &'static str, title: impl Into<SharedString>, cx: &App) -> Div {
    let palette = Palette::of(cx);
    h_flex()
        .flex_1()
        .min_w_0()
        .gap(space::SM)
        .child(
            svg()
                .path(mark)
                .size(icon::XS)
                .flex_none()
                .text_color(palette.text.muted),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(typography::LABEL.size)
                .line_height(typography::LABEL.line_height)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(palette.text.primary)
                .child(title.into()),
        )
}

/// A quiet line under the strip's first line, aligned with the title.
pub(crate) fn note(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .min_w_0()
        .truncate()
        .text_size(typography::SMALL.size)
        .line_height(typography::SMALL.line_height)
        .text_color(Palette::of(cx).text.muted)
        .child(text.into())
}
