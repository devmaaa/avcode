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
use crate::theme::scale::{space, typography};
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
    let toggle = wire(toggle.compact(), left.on_toggle_sidebar);
    let brand = h_flex()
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
                    .child(layout::BRAND_WORD),
            )
        });
    let history = h_flex()
        .flex_none()
        .items_center()
        .gap(space::XXS)
        .child(wire(back, left.on_back))
        .child(wire(forward, left.on_forward));
    // With the sidebar open its toggle stands at the sidebar's right edge,
    // as in the design; with it closed the toggle leads the row.
    h_flex()
        .h_full()
        .items_center()
        .pl(left.metrics.left_inset)
        .gap(space::XS)
        .map(|row| {
            if left.sidebar_visible {
                row.flex_1()
                    .min_w_0()
                    .pr(layout::SIDEBAR_TOGGLE_INSET)
                    .child(brand)
                    .child(history)
                    .child(div().flex_1())
                    .child(toggle)
            } else {
                row.flex_none()
                    .pr(space::XS)
                    .child(toggle)
                    .child(brand)
                    .child(history)
            }
        })
}

/// The thread's title, then its working folder in the quiet type
/// ("· avcode"); the full path is in the tooltip.
pub(super) fn breadcrumb(
    folder: Option<String>,
    full_path: Option<&str>,
    title: SharedString,
    metrics: TitleRowLayout,
    cx: &App,
) -> Div {
    let palette = Palette::of(cx);
    let folder = folder.filter(|_| metrics.show_folder);
    let tooltip: SharedString = match full_path {
        Some(path) if folder.is_some() => format!("{title}\n{path}").into(),
        _ => title.clone(),
    };
    let mut title_font = font(cx.theme().font_family.clone());
    title_font.weight = FontWeight::SEMIBOLD;
    let meta = folder.map(|name| label::Meta {
        text: format!("· {name}").into(),
        font: font(cx.theme().font_family.clone()),
        color: palette.text.muted.into(),
    });
    h_flex().flex_1().min_w_0().h_full().items_center().child(
        div()
            .id("title-thread-name")
            .test_support()
            .role(Role::Label)
            .aria_label(title.clone())
            .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .child(label::label_with_meta(
                title,
                title_font,
                palette.text.primary.into(),
                meta,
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
                    .text_size(typography::CAPTION.size)
                    .line_height(typography::CAPTION.line_height)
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
