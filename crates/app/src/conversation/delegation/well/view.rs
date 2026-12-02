//! The well's frame, header and body. The header is one button that folds
//! the body; the body scrolls inside the well past 288 and draws only the
//! rows in its window ([`super::layout::slice`]).

use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::button::Button;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::Well;
use super::layout;
use super::model::{self, Copy, Meter, Tone};
use super::row::{self, RowInput};
use crate::conversation::child_card::DELEGATED_MARK;
use crate::surface::press::{Press, looks};
use crate::surface::texture_button;
use crate::surface::{EtchedSeparator, scroll_area, turned};
use crate::theme::motion;
use crate::theme::scale::{icon, typography};
use crate::theme::tokens::{Palette, shadow};
use crate::tool_card::contained_scroll;

/// The well's outer radius: its rows' 8 and the body's 5 padding.
pub(super) const RADIUS: Pixels = px(13.);
const HEAD: Pixels = px(36.);
const HEAD_PAD_X: Pixels = px(12.);
const HEAD_GAP: Pixels = px(9.);
const PILL: Size<Pixels> = Size {
    width: px(15.),
    height: px(4.),
};
const PILL_GAP: Pixels = px(3.);
const BAR: Size<Pixels> = Size {
    width: px(68.),
    height: px(5.),
};

pub(super) fn well(well: Well, cx: &App) -> AnyElement {
    let palette = Palette::of(cx);
    let frame = div()
        .id(("recessed-well", well.key))
        .test_support()
        .w_full()
        .min_w_0()
        .rounded(RADIUS)
        .bg(palette.surface.sidebar.background)
        .shadow(shadow::sunken(palette.dark));
    if well.tally.count == 0 {
        return frame.child(empty(palette)).into_any_element();
    }
    let header = header(
        &well,
        model::meter(&well.tally),
        model::copy(&well.tally, &well.overlaps),
        cx,
    );
    let folded = well.folded;
    frame
        .child(header)
        .when(!folded, |frame| {
            frame.child(EtchedSeparator).child(body(well, cx))
        })
        .into_any_element()
}

fn empty(palette: &Palette) -> Div {
    h_flex()
        .w_full()
        .justify_center()
        .gap(px(7.))
        .px(px(14.))
        .py(px(16.))
        .text_size(typography::CONTROL.size)
        .text_color(palette.text.muted)
        .child(
            svg()
                .path(DELEGATED_MARK)
                .size(icon::XS)
                .text_color(palette.text.muted),
        )
        .child(model::EMPTY)
}

fn header(well: &Well, meter: Meter, copy: Copy, cx: &App) -> Press<Button> {
    let palette = Palette::of(cx);
    let key = well.key;
    let folded = well.folded;
    let owner = well.owner.clone();
    // Every group's count is said, not only the ones the line names.
    let label = format!(
        "{} {}{}. {}",
        copy.title,
        copy.ratio,
        copy.overlap
            .as_deref()
            .map_or_else(String::new, |overlap| format!(" {overlap}")),
        model::spoken(&well.tally)
    );
    let button = Button::new(("recessed-well-head", key))
        .w_full()
        .h(HEAD)
        .px(HEAD_PAD_X)
        .gap(HEAD_GAP)
        .justify_start()
        .aria_expanded(!folded)
        .accessibility_label(label)
        .child(meter_view(key, meter, palette))
        .child(copy_view(copy, palette))
        .child(turned(
            ("recessed-well-chevron", key),
            svg()
                .path("icons/chevron-down.svg")
                .size(icon::XS)
                .flex_none()
                .text_color(palette.text.muted),
            (folded, -0.25),
            motion::TURN,
        ))
        .on_click(move |_, _, cx| {
            let _ = owner
                .view
                .update(cx, |view, cx| view.toggle_item(&owner.tab, key, cx));
        });
    let corners = if folded {
        Corners::all(RADIUS)
    } else {
        Corners {
            top_left: RADIUS,
            top_right: RADIUS,
            bottom_left: px(0.),
            bottom_right: px(0.),
        }
    };
    texture_button::adopt_look(
        ("recessed-well-head", key),
        button,
        looks::row(palette, palette.text.muted),
        motion::ROW,
        px(0.),
        cx,
    )
    .corners(corners)
}

/// A tone's token, as the sidebar's mark for that state takes it.
fn tone_color(tone: Tone, palette: &Palette) -> Rgba {
    match tone {
        Tone::Attention | Tone::Limited => palette.state.attention.mark,
        Tone::Done => palette.state.success.mark,
        Tone::Failed => palette.state.failure.mark,
        Tone::Running => palette.state.working.mark,
        Tone::Declined | Tone::Cancelled => palette.state.neutral.mark,
        Tone::Quiet => palette.surface.edge_strong,
    }
}

/// A limit and a refusal are drawn hollow in their token, so neither
/// reads as the filled pill of another state with the same token.
fn hollow(tone: Tone) -> bool {
    matches!(tone, Tone::Limited | Tone::Declined)
}

/// One pill, or one bar segment, of `tone`.
fn painted(element: Div, tone: Tone, palette: &Palette) -> Div {
    let ink = tone_color(tone, palette);
    if hollow(tone) {
        element.border(px(1.)).border_color(ink)
    } else {
        element.bg(ink)
    }
}

fn meter_view(key: usize, meter: Meter, palette: &Palette) -> AnyElement {
    match meter {
        Meter::None => div().into_any_element(),
        Meter::Pills(tones) => h_flex()
            .flex_none()
            .gap(PILL_GAP)
            .children(tones.into_iter().enumerate().map(|(index, tone)| {
                painted(
                    div().w(PILL.width).h(PILL.height).rounded(PILL.height),
                    tone,
                    palette,
                )
                .id(SharedString::from(format!("well-pill-{key}-{index}")))
                .test_support()
            }))
            .into_any_element(),
        Meter::Bar(segments) => {
            let last = segments.len().saturating_sub(1);
            // GPUI clips to rectangles: the end segments round themselves.
            h_flex()
                .flex_none()
                .w(BAR.width)
                .h(BAR.height)
                .gap(px(1.))
                .rounded(BAR.height)
                .bg(palette.surface.edge_soft)
                .children(
                    segments
                        .into_iter()
                        .enumerate()
                        .map(|(index, (tone, count))| {
                            let mut segment =
                                painted(div().h_full().flex_basis(px(0.)), tone, palette);
                            segment.style().flex_grow = Some(count as f32);
                            segment
                                .when(index == 0, |segment| segment.rounded_l(BAR.height))
                                .when(index == last, |segment| segment.rounded_r(BAR.height))
                        }),
                )
                .into_any_element()
        }
    }
}

fn copy_view(copy: Copy, palette: &Palette) -> Div {
    h_flex()
        .flex_1()
        .min_w_0()
        .gap(px(6.))
        .overflow_hidden()
        .whitespace_nowrap()
        .text_size(typography::CONTROL.size)
        .text_color(palette.text.muted)
        .child(
            div()
                .flex_none()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(palette.text.primary)
                .child(copy.title),
        )
        .child(div().flex_none().child(copy.ratio))
        .children(copy.issues.map(|issues| {
            div()
                .flex_none()
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.text.secondary)
                // Recorded as painted, so a check reads what is drawn.
                .child(SharedString::from(issues.clone()).test_text(issues))
        }))
        .children(copy.overlap.map(|overlap| {
            div()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.state.attention.foreground)
                .child(overlap)
        }))
}

fn body(well: Well, cx: &App) -> impl IntoElement {
    let Well {
        key,
        overlaps,
        rows: layout,
        drawn,
        slice,
        scroll,
        grid,
        owner,
        ..
    } = well;
    let reserve_cancel = drawn.iter().any(|(_, controls)| controls.cancel.is_some());
    let last = layout.count.saturating_sub(1);
    let rows: Vec<Div> = slice
        .rows
        .clone()
        .zip(&drawn)
        .map(|(index, (row, controls))| {
            row::row(
                RowInput {
                    row,
                    controls,
                    grid,
                    overlaps: &overlaps,
                    reserve_cancel,
                    owner: &owner,
                    pitch: layout.pitch(index),
                    last: index == last,
                },
                cx,
            )
        })
        .collect();
    let content = v_flex()
        .w_full()
        .p(layout::PAD)
        .child(div().flex_none().h(slice.before))
        .children(rows)
        .child(div().flex_none().h(slice.after));
    let area = div().id(("recessed-well-scroll", key)).w_full();
    let area = contained_scroll::with_handle(area, scroll.clone(), content);
    let height = layout.body_height();
    div()
        .id(("recessed-well-body", key))
        .test_support()
        .w_full()
        .h(height)
        .child(scroll_area(area, &scroll, cx).size_full())
}
