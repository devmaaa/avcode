//! What a `chart` fence shows when it is not drawn: a calm placeholder while it streams,
//! and the ordinary code block with one quiet line saying why once it is invalid.

use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};

use super::layout;
use super::measure::measured_height;
use crate::theme::scale::{radius, typography};

/// A placeholder as tall as the chart the partial description will most likely become.
pub(crate) fn placeholder(partial: &str, cx: &App) -> AnyElement {
    let shape = layout::guess_shape(partial);
    let colors = cx.theme();
    div()
        .id("chart-placeholder")
        .relative()
        .w_full()
        .aria_label("Drawing chart")
        .child(measured_height(move |width| {
            layout::block_height(&shape, width)
        }))
        .child(
            v_flex()
                .absolute()
                .inset_0()
                .justify_center()
                .items_center()
                .rounded(radius::MD)
                .bg(colors.muted.opacity(0.35))
                .child(
                    div()
                        .text_size(typography::SMALL.size)
                        .text_color(colors.muted_foreground)
                        .child("Drawing chart…"),
                ),
        )
        .into_any_element()
}

/// The description as an ordinary code block, with the reason it was not drawn under it.
pub(crate) fn invalid(key: u64, source: &str, reason: &str, cx: &App) -> AnyElement {
    let block = format!("```json\n{}\n```", source.trim_end());
    v_flex()
        .w_full()
        .gap(px(4.))
        .child(crate::markdown::view(
            ("chart-fallback", key),
            &block,
            None,
            cx,
        ))
        .child(
            div()
                .text_size(typography::SMALL.size)
                .text_color(cx.theme().muted_foreground)
                .child(format!("Chart not drawn: {reason}")),
        )
        .into_any_element()
}
