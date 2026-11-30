//! Pie and donut charts on the component library's `PieChart`, with a legend that
//! carries each slice's value and share, and the total in a donut's centre.

use std::sync::Arc;

use gpui_kit::component::chart::PieChart;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, ElementId, FontWeight, Hsla, IntoElement, ParentElement as _, SharedString,
    Styled as _, div, px,
};

use super::layout;
use super::number::{format_value, format_value_with_unit, truncate_label, unit_name};
use super::palette;
use super::spec::{ChartKind, ChartSpec};
use crate::theme::scale::{space, typography};

#[derive(Clone)]
struct Slice {
    label: SharedString,
    value: f64,
    color: Hsla,
}

/// Share of `value` in `total` as a whole percentage, `0%` for an empty total.
pub(crate) fn share(value: f64, total: f64) -> String {
    if total > 0.0 {
        format!("{:.0}%", value / total * 100.0)
    } else {
        "0%".into()
    }
}

pub(crate) fn render(id: ElementId, spec: &Arc<ChartSpec>, dark: bool, cx: &App) -> AnyElement {
    let Some(series) = spec.series.first() else {
        return div().into_any_element();
    };
    let total: f64 = series.values.iter().sum();
    let slices: Vec<Slice> = spec
        .labels
        .iter()
        .zip(&series.values)
        .enumerate()
        .map(|(index, (label, &value))| Slice {
            label: label.clone().into(),
            value,
            color: palette::series_color(index, dark),
        })
        .collect();
    let unit = spec.unit.as_deref();
    let donut = spec.kind == ChartKind::Donut;
    h_flex()
        .w_full()
        .flex_wrap()
        .items_center()
        .gap(px(layout::RING_GAP))
        .child(ring(id, &slices, donut, total, unit, cx))
        .child(legend(&slices, total, unit, cx))
        .into_any_element()
}

fn ring(
    id: ElementId,
    slices: &[Slice],
    donut: bool,
    total: f64,
    unit: Option<&str>,
    cx: &App,
) -> gpui_kit::Div {
    let colors = cx.theme();
    let size = px(layout::RING_SIZE);
    let frame = div().relative().flex_shrink_0().w(size).h(size);
    if total <= 0.0 {
        let empty = div()
            .absolute()
            .inset(px(4.))
            .rounded_full()
            .border(px(if donut { 24. } else { 1. }))
            .border_color(colors.border);
        return frame
            .child(empty)
            .child(center("0", "all zero".to_owned(), cx));
    }
    let unit_owned = unit.map(str::to_owned);
    let visible: Vec<Slice> = slices.iter().filter(|s| s.value > 0.0).cloned().collect();
    let pad = if visible.len() > 1 { 0.02 } else { 0.0 };
    let chart = PieChart::new(visible)
        .id(id)
        .appear(false)
        .outer_radius(layout::RING_SIZE / 2.0 - 2.0)
        .inner_radius_ratio(if donut { 0.64 } else { 0.0 })
        .pad_angle(pad)
        .value(|slice| slice.value as f32)
        .color(|slice| slice.color)
        .tooltip_name(|slice| slice.label.clone())
        .tooltip_value(move |slice, _, share| {
            let value = format_value_with_unit(slice.value, unit_owned.as_deref());
            format!("{value} · {share:.0}%").into()
        });
    let frame = frame.child(chart);
    if donut {
        let caption = unit.map_or_else(
            || "total".to_owned(),
            |unit| format!("{} total", unit_name(unit)),
        );
        frame.child(center(&format_value(total), caption, cx))
    } else {
        frame
    }
}

fn center(value: &str, caption: String, cx: &App) -> gpui_kit::Div {
    v_flex()
        .absolute()
        .inset_0()
        .items_center()
        .justify_center()
        .child(
            div()
                .text_size(typography::HEADING.size)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(cx.theme().foreground)
                .child(value.to_owned()),
        )
        .child(
            div()
                .text_size(typography::SMALL.size)
                .text_color(cx.theme().muted_foreground)
                .child(caption),
        )
}

fn legend(slices: &[Slice], total: f64, unit: Option<&str>, cx: &App) -> gpui_kit::Div {
    let colors = cx.theme();
    v_flex()
        .flex_1()
        .min_w(px(layout::PIE_LEGEND_MIN))
        .max_w(px(layout::PIE_LEGEND_MAX))
        .children(slices.iter().map(|slice| {
            h_flex()
                .h(px(layout::LEGEND_ROW))
                .items_center()
                .gap(space::SM)
                .text_size(typography::SMALL.size)
                .child(
                    div()
                        .size(px(8.))
                        .rounded(px(2.))
                        .flex_shrink_0()
                        .bg(slice.color),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(colors.foreground)
                        .child(truncate_label(&slice.label, layout::MAX_LEGEND_LABEL_CHARS)),
                )
                .child(
                    div()
                        .text_color(colors.foreground)
                        .child(format_value_with_unit(slice.value, unit)),
                )
                .child(
                    div()
                        .w(px(36.))
                        .text_right()
                        .text_color(colors.muted_foreground)
                        .child(share(slice.value, total)),
                )
        }))
}
