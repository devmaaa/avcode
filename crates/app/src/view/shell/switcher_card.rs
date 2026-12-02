//! The parts of the switcher card: its height, one result line, the footer,
//! and the dimmed layer it shares with the delete confirmation.

use gpui_kit::component::button::Button;
use gpui_kit::component::h_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::WorkspaceView;
use super::switcher::ResultRow;
use crate::sidebar_status::Status;
use crate::surface::press::looks;
use crate::surface::texture_button;
use crate::theme;
use crate::theme::motion;
use crate::theme::scale::{border, concentric_radius, control, icon, radius, space, typography};
use crate::theme::tokens::Palette;
use crate::view::sidebar::marks;

/// As tall as its results, up to [`theme::SWITCHER_HEIGHT`] and the room
/// below the title row, so a short list leaves no empty card.
pub(super) fn switcher_height(count: usize, window_height: Pixels) -> Pixels {
    let rows = control::LIST_ROW * count as f32 + space::XS * 2.;
    let room = window_height - control::TITLE_ROW - space::XL * 2.;
    (theme::SWITCHER_CHROME + rows)
        .min(theme::SWITCHER_HEIGHT)
        .min(room)
}

pub(super) fn switcher_footer(count: usize, palette: &Palette) -> Div {
    h_flex()
        .flex_none()
        .justify_between()
        .px(space::LG)
        .py(space::SM)
        .text_size(typography::SMALL.size)
        .line_height(typography::SMALL.line_height)
        .text_color(palette.text.muted)
        .child(format!(
            "{count} {}",
            if count == 1 { "result" } else { "results" }
        ))
        .child("↑ ↓ Move   ↵ Open   Esc Close")
}

pub(super) fn result_row(
    row: &ResultRow,
    status: Option<Status>,
    index: usize,
    focus: Option<&FocusHandle>,
    window: &Window,
    cx: &Context<WorkspaceView>,
) -> impl IntoElement {
    let palette = Palette::of(cx);
    let selected = focus.is_some();
    let focused = focus.is_some_and(|focus| focus.is_focused(window));
    let hairline = border::hairline(window.scale_factor());
    let (edge_width, edge): (Pixels, Hsla) = if focused {
        (border::STANDARD, palette.accent.focus_ring.into())
    } else if selected {
        (hairline, palette.control.selected_border.into())
    } else {
        (hairline, transparent_black())
    };
    let mark = match status {
        Some(status) => marks::status_mark(status, format!("switcher-status-{index}").into(), cx),
        None => svg()
            .path("icons/chevron-right.svg")
            .size(icon::XS)
            .flex_none()
            .text_color(palette.text.muted)
            .into_any_element(),
    };
    let label = match status {
        Some(status) if status != Status::Idle => {
            format!("{} · {} · {}", row.title, status.label(), row.detail)
        }
        _ => format!("{} · {}", row.title, row.detail),
    };
    let corner = concentric_radius(radius::XL, space::SM);
    let look = looks::listed(
        palette,
        selected.then_some(palette.control.selected),
        Vec::new(),
        palette.text.primary,
    );
    let button = Button::new(("switcher-result", index))
        .w_full()
        .h_full()
        .px(space::SM)
        .border(edge_width)
        .border_color(edge)
        .when_some(focus, |button, focus| button.track_focus(focus))
        .tab_stop(false)
        .accessibility_label(label)
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .items_center()
                .gap(space::SM)
                .child(mark)
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(typography::LABEL.size)
                        .line_height(typography::LABEL.line_height)
                        .text_color(palette.text.primary)
                        .child(row.title.clone()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(typography::SMALL.size)
                        .line_height(typography::SMALL.line_height)
                        .text_color(palette.text.muted)
                        .child(row.detail.clone()),
                ),
        )
        .on_click(cx.listener(move |this, _, window, cx| this.confirm_switcher(index, window, cx)));
    div().h(control::LIST_ROW).child(texture_button::adopt_look(
        ("switcher-result", index),
        button,
        look,
        motion::CHILD_ROW,
        corner,
        cx,
    ))
}

/// The dimmed layer under the switcher and the delete confirmation. Its
/// card sits below the title row, so the row stays readable behind it.
pub(super) fn overlay(
    dismiss: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Stateful<Div> {
    div()
        .id("workspace-overlay")
        .absolute()
        .inset_0()
        .flex()
        .justify_center()
        .items_start()
        .px(space::XL)
        .pt(control::TITLE_ROW + space::XL)
        .pb(space::XL)
        .bg(Palette::of(cx).surface.scrim)
        .occlude()
        .child(
            div()
                .id("dismiss-overlay")
                .absolute()
                .inset_0()
                .on_click(dismiss),
        )
}
