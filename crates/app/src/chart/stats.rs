//! A row of stat tiles drawn on the thread background: label, value, change.
//!
//! The change is coloured only when the description says whether it is good news;
//! an arrow alone says which way it moved, not whether that is good.

use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, FontWeight, IntoElement, ParentElement as _, Styled as _, div, px,
};

use super::layout;
use super::number::truncate_label;
use super::spec::{ChangeDirection, StatTile};
use crate::theme::scale::{space, typography};

const MAX_TILE_LABEL_CHARS: usize = 28;

pub(crate) fn render(tiles: &[StatTile], cx: &App) -> AnyElement {
    let colors = cx.theme();
    h_flex()
        .w_full()
        .flex_wrap()
        .items_start()
        .gap_x(px(layout::TILE_GAP))
        .gap_y(px(layout::TILE_ROW_GAP))
        .children(tiles.iter().map(|tile| {
            let change = tile.change.as_ref().map(|change| {
                let arrow = match tile.direction {
                    Some(ChangeDirection::Up) => "↑ ",
                    Some(ChangeDirection::Down) => "↓ ",
                    Some(ChangeDirection::Flat) => "→ ",
                    None => "",
                };
                let color = match tile.good {
                    Some(true) => colors.success,
                    Some(false) => colors.danger,
                    None => colors.muted_foreground,
                };
                div()
                    .text_size(typography::SMALL.size)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(color)
                    .child(format!("{arrow}{change}"))
            });
            v_flex()
                .flex_1()
                .min_w(px(layout::TILE_MIN_WIDTH))
                .h(px(layout::TILE_HEIGHT))
                .justify_between()
                .child(
                    div()
                        .text_size(typography::SMALL.size)
                        .line_height(px(16.))
                        .text_color(colors.muted_foreground)
                        .truncate()
                        .child(truncate_label(&tile.label, MAX_TILE_LABEL_CHARS)),
                )
                .child(
                    h_flex()
                        .items_baseline()
                        .gap(space::SM)
                        .child(
                            div()
                                .text_size(px(22.))
                                .line_height(px(28.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(colors.foreground)
                                .child(tile.value.clone()),
                        )
                        .children(change),
                )
        }))
        .into_any_element()
}
