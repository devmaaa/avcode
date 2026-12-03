//! One row of the well on its strict grid: the harness mark (16), the title
//! (1.45 parts), the file (1 part, when known) and the state, time and
//! chevron (their own width). A narrow well puts the file on a second line
//! under the title and leaves the time out. Nothing moves under the
//! pointer: the row takes the raised face and the chevron brightens.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::button::Button;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::layout::{self, Grid};
use super::model::{Tone, WellRow};
use super::path::{ROW_PATH, middle};
use super::{Controls, Owner, actions};
use crate::surface::harness_mark;
use crate::surface::press::{self, Press, looks};
use crate::surface::texture_button;
use crate::theme::motion;
use crate::theme::scale::{concentric_radius, icon, typography};
use crate::theme::tokens::Palette;

const PAD_X: Pixels = px(10.);
const PAD_Y: Pixels = px(6.);
const GAP: Pixels = px(10.);
const NARROW_GAP: Pixels = px(8.);
const MARK: Pixels = px(16.);
const TITLE_GROW: f32 = 1.45;
/// The title's line height: 1.45, so stacked diacritics are not cut.
const TITLE_LINE: Pixels = px(18.125);
const TIME_MIN: Pixels = px(24.);

#[derive(Clone, Copy)]
pub(super) struct RowInput<'a> {
    pub(super) row: &'a WellRow,
    pub(super) controls: &'a Controls,
    pub(super) grid: Grid,
    pub(super) overlaps: &'a [String],
    /// Some row of the well can be cancelled: every row keeps the place.
    pub(super) reserve_cancel: bool,
    pub(super) owner: &'a Owner,
    pub(super) pitch: Pixels,
    pub(super) last: bool,
}

pub(super) fn row(input: RowInput<'_>, cx: &App) -> Div {
    let RowInput {
        row,
        controls,
        reserve_cancel,
        owner,
        pitch,
        last,
        ..
    } = input;
    let line = input.grid.pitch(row.file.is_some(), false);
    let face = open_button(&input, line, cx);
    let cancel = controls
        .cancel
        .as_ref()
        .map(|cancel| actions::cancel_button(cancel, row, owner, cx).into_any_element());
    v_flex()
        .w_full()
        .h(pitch)
        .flex_none()
        .when(!last, |outer| outer.mb(layout::GAP))
        .child(
            h_flex()
                .w_full()
                .h(line)
                .gap(px(2.))
                .child(div().flex_1().min_w_0().child(face))
                .when(reserve_cancel, |line| {
                    line.child(
                        div()
                            .flex_none()
                            .w(actions::SLOT)
                            .flex()
                            .items_center()
                            .justify_center()
                            .children(cancel),
                    )
                }),
        )
        .children(
            controls
                .cancel
                .as_ref()
                .and_then(|cancel| actions::confirmation(cancel, owner, cx)),
        )
}

fn open_button(input: &RowInput<'_>, line: Pixels, cx: &App) -> Press<Button> {
    let palette = Palette::of(cx);
    let row = input.row;
    let item = row.item;
    let narrow = input.grid == Grid::Narrow;
    let overlap = row
        .file
        .as_ref()
        .is_some_and(|file| file.editing && input.overlaps.contains(&file.path));
    let first = h_flex()
        .w_full()
        .min_w_0()
        .items_center()
        .gap(if narrow { NARROW_GAP } else { GAP })
        .child(
            div()
                .flex_none()
                .w(MARK)
                .flex()
                .justify_center()
                .child(harness_mark(row.harness, icon::XS, palette)),
        )
        .child(grow(title(row, palette), if narrow { 1. } else { TITLE_GROW }).test_support())
        .when_some(row.file.as_ref().filter(|_| !narrow), |first, file| {
            first.child(grow(file_view(&file.path, overlap, false, palette, cx), 1.))
        })
        .child(meta(row, input.grid, palette));
    let content = match row.file.as_ref().filter(|_| narrow) {
        Some(file) => v_flex().w_full().min_w_0().gap(px(2.)).child(first).child(
            div()
                .w_full()
                .min_w_0()
                .pl(MARK + NARROW_GAP)
                .child(file_view(&file.path, overlap, true, palette, cx)),
        ),
        None => v_flex().w_full().min_w_0().child(first),
    };
    let open = input.controls.open.as_ref();
    let action = open.map_or("Starting", |open| open.label);
    let mut tooltip = row.title.text.clone();
    if let Some(detail) = &input.controls.detail {
        tooltip.push_str(" — ");
        tooltip.push_str(detail);
    }
    let target = open.map(|open| (open.child.clone(), open.decision.clone()));
    let owner = input.owner.clone();
    let button = Button::new(("open-delegation", item))
        .w_full()
        .h(line)
        .px(PAD_X)
        .py(PAD_Y)
        .justify_start()
        .accessibility_label(format!(
            "{}, {}, {}. {action}",
            row.title.text,
            row.state.label(),
            row.elapsed
        ))
        .tooltip(tooltip)
        .child(content)
        .when_some(target, |button, (child, decision)| {
            button.on_click(move |_, window, cx| {
                let _ = owner.view.update(cx, |view, cx| {
                    view.open_delegated_thread(&child, decision.clone(), window, cx);
                });
            })
        });
    let radius = concentric_radius(super::view::RADIUS, layout::PAD);
    texture_button::adopt_look(
        ("open-delegation", item),
        button,
        looks::well_row(palette),
        motion::CHILD_ROW,
        radius,
        cx,
    )
}

/// `element` taking `factor` parts of the space its line has left.
fn grow<E: Styled>(element: E, factor: f32) -> E {
    let mut element = element.min_w_0().flex_basis(px(0.));
    element.style().flex_grow = Some(factor);
    element
}

/// The title, starting beside the mark whatever its script's direction.
fn title(row: &WellRow, palette: &Palette) -> Stateful<Div> {
    div()
        .id(("well-title", row.item))
        .min_w_0()
        .truncate()
        .text_size(typography::ROW.size)
        .line_height(TITLE_LINE)
        .map(|title| {
            if row.title.untitled {
                title
                    .italic()
                    .font_weight(typography::ROW.weight)
                    .text_color(palette.text.muted)
            } else {
                title
                    .font_weight(FontWeight(550.))
                    .text_color(palette.text.primary)
            }
        })
        .child(row.title.text.clone())
}

fn file_view(path: &str, overlap: bool, narrow: bool, palette: &Palette, cx: &App) -> Div {
    let ink = if overlap {
        palette.state.attention.foreground
    } else {
        palette.text.muted
    };
    h_flex()
        .min_w_0()
        .gap(px(4.))
        .font_family(cx.theme().mono_font_family.clone())
        .text_size(if narrow { px(10.5) } else { px(11.) })
        .line_height(px(16.))
        .text_color(ink)
        .child(div().min_w_0().truncate().child(middle(path, ROW_PATH)))
        .when(overlap, |file| {
            file.child(
                div()
                    .flex_none()
                    .font_weight(FontWeight(550.))
                    .child("· overlap"),
            )
        })
}

fn meta(row: &WellRow, grid: Grid, palette: &Palette) -> Div {
    let ink = match Tone::of(row.state) {
        Tone::Attention | Tone::Limited => palette.state.attention.foreground,
        Tone::Done => palette.state.success.foreground,
        Tone::Failed => palette.state.failure.foreground,
        Tone::Running | Tone::Quiet | Tone::Declined | Tone::Cancelled => palette.text.muted,
    };
    let chevron = svg()
        .path("icons/chevron-right.svg")
        .size(icon::XS)
        .flex_none()
        .text_color(palette.text.muted);
    h_flex()
        .flex_none()
        .justify_end()
        .gap(px(8.))
        .whitespace_nowrap()
        .child(
            div()
                .text_size(typography::MICRO.size)
                .font_weight(FontWeight(550.))
                .text_color(ink)
                .child(row.state.label()),
        )
        .when(grid.shows_time(), |meta| {
            meta.child(
                div()
                    .min_w(TIME_MIN)
                    .text_right()
                    .text_size(typography::STAMP.size)
                    .text_color(palette.text.muted)
                    .child(row.elapsed.clone()),
            )
        })
        // Quiet at rest, full under the pointer, a step to the right, all
        // without moving anything else.
        .child(press::follow(chevron, |chevron, lit| {
            let strength = lit.progress.hover;
            chevron
                .relative()
                .left(px(1.5) * strength)
                .opacity(0.35 + 0.65 * strength)
        }))
}
