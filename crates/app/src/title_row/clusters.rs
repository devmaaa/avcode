//! The three parts of the title row: the left cluster (sidebar toggle, app
//! name, back and forward), the breadcrumb (working folder and thread title)
//! and the right cluster (meta text, thread actions, panel toggles).

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::layout::{self, TitleRowLayout};
use super::{ClickHandler, RowAction, label};
use crate::assets;
use crate::surface::IconButton;
use crate::theme::scale::{icon, radius, space, typography};
use crate::theme::tokens::Palette;

pub(super) struct Left {
    pub(super) sidebar_visible: bool,
    pub(super) metrics: TitleRowLayout,
    pub(super) can_go_back: bool,
    pub(super) can_go_forward: bool,
    pub(super) on_toggle_sidebar: Option<ClickHandler>,
    pub(super) on_back: Option<ClickHandler>,
    pub(super) on_forward: Option<ClickHandler>,
}

pub(super) struct Right {
    pub(super) meta: Option<SharedString>,
    pub(super) actions: Vec<RowAction>,
    pub(super) panel_toggles: Vec<RowAction>,
    pub(super) show_actions: bool,
    pub(super) hairline: Pixels,
}

fn wire(button: IconButton, handler: Option<ClickHandler>) -> IconButton {
    match handler {
        Some(handler) => button.on_click(move |event, window, cx| handler(event, window, cx)),
        None => button,
    }
}

pub(super) fn left(left: Left, cx: &App) -> Div {
    let palette = Palette::of(cx);
    let (toggle_icon, toggle_label) = if left.sidebar_visible {
        ("icons/panel-left-close.svg", "Hide sidebar · ⌘B")
    } else {
        ("icons/panel-left-open.svg", "Show sidebar · ⌘B")
    };
    let toggle = IconButton::new("title-toggle-sidebar", toggle_icon, toggle_label)
        .expanded(left.sidebar_visible);
    let back = IconButton::new(
        "title-back",
        "icons/arrow-left.svg",
        layout::history_label(layout::Step::Back, left.can_go_back),
    )
    .compact()
    .disabled(!left.can_go_back);
    let forward = IconButton::new(
        "title-forward",
        "icons/arrow-right.svg",
        layout::history_label(layout::Step::Forward, left.can_go_forward),
    )
    .compact()
    .disabled(!left.can_go_forward);
    h_flex()
        .flex_none()
        .h_full()
        .items_center()
        .pl(left.metrics.left_inset)
        .pr(space::XS)
        .gap(space::XS)
        .child(wire(toggle, left.on_toggle_sidebar))
        .child(
            h_flex()
                .flex_none()
                .items_center()
                .px(space::XS)
                .gap(layout::BRAND_GAP)
                .child(
                    svg()
                        .path(assets::MARK)
                        .w(layout::BRAND_MARK_WIDTH)
                        .h(layout::BRAND_MARK_HEIGHT)
                        .flex_none()
                        .text_color(palette.text.primary),
                )
                .when(left.metrics.show_brand_text, |brand| {
                    brand.child(
                        div()
                            .text_size(typography::LABEL.size)
                            .line_height(typography::LABEL.line_height)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(palette.text.primary)
                            .whitespace_nowrap()
                            .child("avcode"),
                    )
                }),
        )
        .child(
            h_flex()
                .flex_none()
                .items_center()
                .gap(space::XXS)
                .child(wire(back, left.on_back))
                .child(wire(forward, left.on_forward)),
        )
}

pub(super) fn breadcrumb(
    folder: Option<String>,
    full_path: Option<String>,
    title: SharedString,
    metrics: TitleRowLayout,
    cx: &App,
) -> Div {
    let palette = Palette::of(cx);
    let folder = folder.filter(|_| metrics.show_folder);
    let tooltip = title.clone();
    let mut title_font = font(cx.theme().font_family.clone());
    title_font.weight = FontWeight::MEDIUM;
    h_flex()
        .flex_1()
        .min_w_0()
        .h_full()
        .items_center()
        .gap(space::SM)
        .when_some(folder, |row, name| {
            row.child(folder_chip(name, full_path, metrics.folder_max_width, cx))
                .child(
                    div()
                        .flex_none()
                        .text_size(typography::LABEL.size)
                        .text_color(palette.text.disabled)
                        .child("/"),
                )
        })
        .child(
            div()
                .id("title-thread-name")
                .test_support()
                .role(Role::Label)
                .aria_label(title.clone())
                .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .child(label::label(title, title_font, palette.text.primary.into())),
        )
}

fn folder_chip(
    name: String,
    full_path: Option<String>,
    width: Pixels,
    cx: &App,
) -> impl IntoElement {
    let palette = Palette::of(cx);
    h_flex()
        .id("title-working-folder")
        .test_support()
        .flex_none()
        .w(width)
        .items_center()
        .gap(space::XS)
        .rounded(radius::SM)
        .when_some(full_path, |chip, path| {
            chip.tooltip(move |window, cx| Tooltip::new(path.clone()).build(window, cx))
        })
        .child(
            svg()
                .path("icons/folder.svg")
                .size(icon::XS)
                .flex_none()
                .text_color(palette.text.muted),
        )
        .child(
            div()
                .min_w_0()
                .flex_1()
                .overflow_hidden()
                .child(label::label(
                    name.into(),
                    font(cx.theme().font_family.clone()),
                    palette.text.secondary.into(),
                )),
        )
}

pub(super) fn right(right: Right, cx: &App) -> Div {
    let palette = Palette::of(cx);
    let show_actions = right.show_actions && !right.actions.is_empty();
    let has_panels = !right.panel_toggles.is_empty();
    h_flex()
        .flex_none()
        .h_full()
        .items_center()
        .gap(space::XS)
        .when_some(right.meta, |row, text| {
            row.child(
                div()
                    .mr(space::XS)
                    .text_size(typography::SMALL.size)
                    .line_height(typography::SMALL.line_height)
                    .text_color(palette.text.muted)
                    .whitespace_nowrap()
                    .child(text),
            )
        })
        .when(show_actions, |row| {
            row.children(right.actions.into_iter().map(RowAction::into_button))
        })
        .when(show_actions && has_panels, |row| {
            row.child(vertical_rule(right.hairline, palette).mx(space::XXS))
        })
        .when(has_panels, |row| {
            row.child(
                h_flex()
                    .id("title-panel-toggles")
                    .test_support()
                    .flex_none()
                    .items_center()
                    .gap(space::XXS)
                    .children(right.panel_toggles.into_iter().map(RowAction::into_button)),
            )
        })
}

/// A short hairline that separates groups inside the row.
pub(super) fn vertical_rule(hairline: Pixels, palette: &Palette) -> Div {
    div()
        .flex_none()
        .w(hairline)
        .h(layout::RULE_HEIGHT)
        .bg(palette.surface.divider)
}
