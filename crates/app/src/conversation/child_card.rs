//! The card family for work a turn hands on: native subagents and delegated
//! threads. A group of them is one flat raised card; each child is a row with
//! its kind mark, title and state pill, then one quiet line of what it does.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::surface::{StatusPill, TextureCard};
use crate::theme::scale::{border, column, icon, space, typography};
use crate::theme::tokens::{Palette, StateKind};

/// The mark of a native subagent.
pub(crate) const NATIVE_MARK: &str = "icons/bot.svg";
/// The mark of a delegated thread.
pub(crate) const DELEGATED_MARK: &str = "icons/git-branch-plus.svg";

/// What one child row shows.
pub(crate) struct Child {
    pub(crate) mark: &'static str,
    pub(crate) title: SharedString,
    pub(crate) state: StateKind,
    pub(crate) state_label: SharedString,
    pub(crate) detail: Option<SharedString>,
    /// Controls on the title line, before the pill.
    pub(crate) actions: Option<AnyElement>,
}

/// The row's content: mark, title and pill on the first line, the quiet
/// detail on the second, aligned with the title.
pub(crate) fn content(child: Child, cx: &App) -> Div {
    let palette = Palette::of(cx);
    h_flex()
        .w_full()
        .min_w_0()
        .items_start()
        .gap(space::SM)
        .child(
            div()
                .flex_none()
                .h(control_line())
                .flex()
                .items_center()
                .child(
                    svg()
                        .path(child.mark)
                        .size(icon::XS)
                        .text_color(palette.text.muted),
                ),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    h_flex()
                        .w_full()
                        .items_start()
                        .gap(space::SM)
                        .child(
                            // The title keeps its width; the controls wrap
                            // under it when the column is narrow.
                            h_flex()
                                .flex_1()
                                .min_w_0()
                                .flex_wrap()
                                .gap_x(space::SM)
                                .child(
                                    div()
                                        .flex_auto()
                                        .min_w_0()
                                        .min_h(control_line())
                                        .flex()
                                        .items_center()
                                        .child(
                                            div()
                                                .min_w_0()
                                                .truncate()
                                                .text_align(TextAlign::Left)
                                                .text_size(typography::LABEL.size)
                                                .line_height(typography::LABEL.line_height)
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(palette.text.primary)
                                                .child(child.title),
                                        ),
                                )
                                .children(child.actions),
                        )
                        .child(StatusPill::new(child.state, child.state_label)),
                )
                .children(child.detail.map(|detail| detail_line(detail, cx))),
        )
}

/// One quiet line under a child's title.
pub(crate) fn detail_line(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .w_full()
        .min_w_0()
        .truncate()
        .text_align(TextAlign::Left)
        .text_size(typography::SMALL.size)
        .line_height(typography::SMALL.line_height)
        .text_color(Palette::of(cx).text.muted)
        .child(text.into())
}

/// A group of child rows in one flat raised card, an etched hairline between
/// rows. `attention` tints the card's edge when one of them needs the person.
pub(crate) fn group(
    rows: impl IntoIterator<Item = AnyElement>,
    attention: Option<StateKind>,
    window: &Window,
    cx: &App,
) -> TextureCard {
    let hairline = border::hairline(window.scale_factor());
    let separator = Palette::of(cx).surface.separator_top;
    TextureCard::raised()
        .flat()
        .when_some(attention, TextureCard::state_border)
        .children(rows.into_iter().enumerate().map(|(index, row)| {
            div()
                .w_full()
                .when(index > 0, |row| {
                    row.border_t(hairline).border_color(separator)
                })
                .child(row)
                .into_any_element()
        }))
}

/// Padding inside one child row.
pub(crate) fn row_frame() -> Div {
    v_flex()
        .w_full()
        .min_w_0()
        .px(space::MD)
        .py(column::CARD_INSET)
        .gap(space::XS)
}

/// The height of the title line: the pill's height, so the mark, the title
/// and the pill share one centre.
fn control_line() -> Pixels {
    crate::theme::scale::control::PILL_HEIGHT
}
