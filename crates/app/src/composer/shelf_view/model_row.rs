//! One row of the harness shelf's list (the design's `.m-row`): the model's
//! name, its check or its tag, the key cap that chooses it, and the star
//! that pins it.

use gpui_kit::component::h_flex;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::super::dock::shelf::{Pick, Row};
use crate::surface::press::{self, Press, looks};
use crate::surface::{KeyCap, texture_button, tweened};
use crate::theme::motion;
use crate::theme::scale::{icon, shelf, typography};
use crate::theme::tokens::Palette;
use crate::view::WorkspaceView;

/// What a row needs besides its data.
pub(super) struct Place {
    pub(super) index: usize,
    pub(super) highlighted: bool,
    /// The digit of its ⌘ shortcut, when the row has one and caps show.
    pub(super) key: Option<usize>,
}

pub(super) fn render(row: &Row, place: &Place, cx: &Context<WorkspaceView>) -> AnyElement {
    let palette = Palette::of(cx);
    let index = place.index;
    let label_color = if !row.enabled {
        palette.text.muted
    } else if row.selected {
        palette.text.primary
    } else {
        palette.text.secondary
    };
    let mut accessible = format!("{}, {}", row.label, row.detail);
    if let Some(key) = place.key {
        accessible.push_str(&format!(", ⌘{key}"));
    }
    let line = h_flex()
        .id(row.id.clone())
        .test_support()
        .role(Role::ListBoxOption)
        .aria_label(accessible)
        .aria_selected(row.selected)
        .w_full()
        .flex_none()
        .h(shelf::MODEL_ROW)
        .px(shelf::ROW_X)
        .gap(shelf::MODEL_GAP)
        .rounded(shelf::TAB_RADIUS)
        .text_size(typography::CONTROL.size)
        .text_color(label_color)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_weight(if row.selected {
                    FontWeight(550.)
                } else {
                    FontWeight::NORMAL
                })
                .child(row.label.clone()),
        )
        .child(if row.selected {
            svg()
                .path("icons/check.svg")
                .size(icon::GLYPH)
                .flex_none()
                .text_color(palette.text.primary)
                .into_any_element()
        } else {
            div()
                .flex_shrink(1.)
                .min_w_0()
                .max_w(shelf::TAG_MAX)
                .truncate()
                .text_size(typography::STAMP.size)
                .text_color(palette.text.muted)
                .child(row.detail.clone())
                .into_any_element()
        })
        .children(place.key.map(|key| KeyCap::new(format!("⌘{key}"))))
        .child(pin(row, place.highlighted, cx))
        .when(row.enabled, |line| {
            line.cursor_pointer()
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.pick_shelf_row(index, window, cx);
                }))
        });
    // The prototype's rows switch their fill at once under the pointer.
    let fill = if place.highlighted {
        Some(palette.control.selected)
    } else {
        row.selected.then_some(palette.control.active)
    };
    let look = looks::listed(palette, fill, Vec::new(), label_color);
    Press::new(
        SharedString::from(format!("{}-face", row.id)),
        line,
        look,
        motion::INSTANT,
    )
    .rounded(shelf::TAB_RADIUS)
    .disabled(!row.enabled)
    .inked()
    .into_any_element()
}

/// The star: shown while the row is pinned, hovered or highlighted; it
/// keeps its place otherwise, so nothing shifts under the pointer.
fn pin(row: &Row, highlighted: bool, cx: &Context<WorkspaceView>) -> AnyElement {
    let slot = div().flex_none().size(shelf::PIN);
    let (Some(pinned), Pick::Model(tab, id)) = (row.pin, &row.pick) else {
        return slot.into_any_element();
    };
    let palette = Palette::of(cx);
    let (tab, id) = (*tab, id.clone());
    let label = if pinned { "Unpin model" } else { "Pin model" };
    let pin_id = SharedString::from(format!("{}-pin", row.id));
    let star = h_flex()
        .id(pin_id.clone())
        .test_support()
        .role(Role::Button)
        .aria_label(format!("{label}, {}", row.label))
        .flex_none()
        .size(shelf::PIN)
        .justify_center()
        .rounded(shelf::PIN_RADIUS)
        .text_color(if pinned {
            palette.state.attention.mark
        } else {
            palette.text.muted
        })
        .cursor_pointer()
        .tooltip(move |window, cx| Tooltip::new(format!("{label} · ⌘D")).build(window, cx))
        .child(
            svg()
                .path(if pinned {
                    "icons/star-fill.svg"
                } else {
                    "icons/star.svg"
                })
                .size(icon::GLYPH)
                .text_color(if pinned {
                    palette.state.attention.mark
                } else {
                    palette.text.muted
                }),
        )
        .on_click(cx.listener(move |view, _, window, cx| {
            cx.stop_propagation();
            view.toggle_pin(tab, &id, window, cx);
        }));
    let star = texture_button::quiet(
        SharedString::from(format!("{pin_id}-face")),
        star,
        shelf::PIN_RADIUS,
        false,
        cx,
    );
    // Unpinned, the star fades in with the row's hover (`.pin-btn`, 100ms)
    // and stays reachable while transparent, so nothing shifts.
    let fade = SharedString::from(format!("{pin_id}-fade"));
    let always = pinned || highlighted;
    press::follow(div().flex_none().child(star), move |slot, lit| {
        let shown = if always || lit.hovered { 1. } else { 0. };
        tweened(fade, slot, (shown, motion::ROW), |slot, value| {
            slot.opacity(value)
        })
    })
    .into_any_element()
}
