//! The title row in a child thread: `Parent / <child>`. The first step is
//! a button with the parent's harness mark and the word "Parent" (the
//! parent's title in its tooltip and accessible name) that goes back up the
//! tree; the second is the child's harness mark and its title.

use avcode_events::Harness;
use gpui_kit::component::button::Button;
use gpui_kit::component::h_flex;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::ClickHandler;
use crate::surface::harness_mark;
use crate::surface::texture_button::{self, Tone};
use crate::theme::scale::{icon, radius, space, typography};
use crate::theme::tokens::Palette;

/// The way back to the parent of the open child thread.
#[derive(Clone)]
pub(crate) struct ParentCrumb {
    pub(crate) parent_title: SharedString,
    pub(crate) parent_harness: Harness,
    pub(crate) child_harness: Harness,
    /// The child is a delegated thread with a blank title: its title,
    /// "Untitled agent", is drawn in italics and muted.
    pub(crate) child_untitled: bool,
    pub(crate) on_click: ClickHandler,
}

/// The crumbs and the child's title, filling the row's title place.
pub(super) fn crumbs(crumb: ParentCrumb, title: SharedString, cx: &App) -> Div {
    let palette = Palette::of(cx);
    let ParentCrumb {
        parent_title,
        parent_harness,
        child_harness,
        child_untitled,
        on_click,
    } = crumb;
    let tooltip: SharedString = format!("Back to {parent_title}").into();
    let button = Button::new("title-parent")
        .compact()
        .gap(space::XS)
        .child(harness_mark(parent_harness, icon::XS, palette))
        .child(texture_button::label("Parent").text_size(typography::ROW.size))
        .accessibility_label(format!("Parent thread, {parent_title}"))
        .tooltip(tooltip)
        .on_click(move |event, window, cx| on_click(event, window, cx));
    let button = texture_button::adopt("title-parent", button, Tone::Ghost, radius::SM, cx);
    let child_title = title.clone();
    h_flex()
        .flex_1()
        .min_w_0()
        .h_full()
        .items_center()
        .gap(space::XS)
        .child(
            div()
                .flex_none()
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .child(button),
        )
        .child(
            div()
                .flex_none()
                .text_color(palette.text.disabled)
                .child("/"),
        )
        .child(harness_mark(child_harness, icon::XS, palette))
        .child(
            div()
                .id("title-thread-name")
                .test_support()
                .role(Role::Label)
                .aria_label(title.clone())
                .tooltip(move |window, cx| Tooltip::new(child_title.clone()).build(window, cx))
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(typography::LABEL.size)
                .map(|name| {
                    if child_untitled {
                        name.italic()
                            .font_weight(FontWeight::NORMAL)
                            .text_color(palette.text.muted)
                    } else {
                        name.font_weight(FontWeight::SEMIBOLD)
                            .text_color(palette.text.primary)
                    }
                })
                .child(title),
        )
}
