//! Painting horizontal bars: row labels on the left edge of the reply column, bars,
//! value labels at their ends, and the value axis when the bars carry no labels.

use gpui_kit::base::plot::label::Text;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{App, Bounds, Hsla, Pixels, TextAlign, Window, point};

use super::bars::{BarsPlot, label};
use super::geometry::{DataEnd, Mark, Stack, hairline, outermost};
use super::layout;
use super::number::{format_tick, format_value, truncate_label};
use super::palette;

const GAP: f32 = 2.0;
const MIN_BAR: f32 = 2.0;

pub(super) fn paint(
    plot: &BarsPlot,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &App,
) -> Vec<Text> {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let rect = plot.rect;
    let mut labels = Vec::new();
    if !plot.direct {
        value_axis(plot, bounds, window, cx, &mut labels);
    }
    let (_, stride) = layout::horizontal_pitch(&plot.shape, rect.width);
    let slot = rect.height / plot.spec.labels.len().max(1) as f32;
    for (category, text) in plot.spec.labels.iter().enumerate() {
        let center = rect.top + slot * (category as f32 + 0.5);
        if category % stride == 0 {
            let short = truncate_label(text, layout::MAX_ROW_LABEL_CHARS);
            let color = theme.foreground.opacity(0.8 * plot.opacity(category));
            labels.push(label(short, point(0.0, center - 8.0), color).align(TextAlign::Left));
        }
        let row = Row {
            category,
            center,
            slot,
        };
        if plot.spec.stacked {
            stacked_row(plot, row, bounds, window);
        } else {
            grouped_row(plot, row, bounds, window, &mut labels, muted);
        }
    }
    let zero = (rect.left + plot.scale.ratio(0.0) * rect.width).round();
    hairline(
        bounds,
        [zero - 0.5, rect.top, 1.0, rect.height],
        palette::baseline_color(muted, plot.dark),
        window,
    );
    if let Some(title) = &plot.spec.x_title {
        let y = rect.bottom()
            + if plot.direct {
                4.0
            } else {
                layout::AXIS_BAND + 2.0
            };
        labels.push(
            label(title.clone(), point(rect.left + rect.width / 2.0, y), muted)
                .align(TextAlign::Center),
        );
    }
    labels
}

fn value_axis(
    plot: &BarsPlot,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &App,
    labels: &mut Vec<Text>,
) {
    let theme = cx.theme();
    let rect = plot.rect;
    let grid = palette::grid_color(theme.border, plot.dark);
    let ticks = &plot.scale.ticks;
    let stride = layout::label_stride(ticks.len(), rect.width, 6);
    for (index, &tick) in ticks.iter().enumerate() {
        let x = (rect.left + plot.scale.ratio(tick) * rect.width).round();
        if tick != 0.0 {
            hairline(bounds, [x, rect.top, 1.0, rect.height], grid, window);
        }
        if index % stride == 0 {
            let align = if index + 1 == ticks.len() && index > 0 {
                TextAlign::Right
            } else {
                TextAlign::Center
            };
            labels.push(
                label(
                    format_tick(tick),
                    point(x, rect.bottom() + 6.0),
                    theme.muted_foreground,
                )
                .align(align),
            );
        }
    }
}

fn stacked_row(plot: &BarsPlot, row: Row, bounds: Bounds<Pixels>, window: &mut Window) {
    let Row {
        category,
        center,
        slot,
    } = row;
    let rect = plot.rect;
    let thick = (slot * 0.62).clamp(3.0, 18.0);
    let x_of = |v: f64| rect.left + plot.scale.ratio(v) * rect.width;
    let values = || {
        plot.spec
            .series
            .iter()
            .map(move |s| s.values.get(category).copied().unwrap_or(0.0))
    };
    let (outer_pos, outer_neg) = (outermost(values(), true), outermost(values(), false));
    let mut stack = Stack::default();
    for (index, value) in values().enumerate() {
        if value == 0.0 {
            continue;
        }
        let (from, to) = stack.push(value);
        let (a, b) = (x_of(from), x_of(to));
        let gap = if from == 0.0 { 0.0 } else { GAP };
        let (x, w) = if value > 0.0 {
            (a.min(b) + gap, (a - b).abs() - gap)
        } else {
            (a.min(b), (a - b).abs() - gap)
        };
        let outer = Some(index) == outer_pos || Some(index) == outer_neg;
        let end = match (outer, value > 0.0) {
            (true, true) => DataEnd::Right,
            (true, false) => DataEnd::Left,
            _ => DataEnd::None,
        };
        let color = palette::series_color(index, plot.dark).opacity(plot.opacity(category));
        Mark {
            x,
            y: center - thick / 2.0,
            w: w.max(1.0),
            h: thick,
            color,
            end,
        }
        .paint(bounds, window);
    }
}

/// One category's row: its index, vertical centre and height.
#[derive(Clone, Copy)]
struct Row {
    category: usize,
    center: f32,
    slot: f32,
}

fn grouped_row(
    plot: &BarsPlot,
    row: Row,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    labels: &mut Vec<Text>,
    ink: Hsla,
) {
    let Row {
        category,
        center,
        slot,
    } = row;
    let rect = plot.rect;
    let n = plot.spec.series.len().max(1);
    let gaps = GAP * (n - 1) as f32;
    let thick = ((slot * 0.7 - gaps) / n as f32).clamp(2.0, 18.0);
    let top = center - (thick * n as f32 + gaps) / 2.0;
    let zero = (rect.left + plot.scale.ratio(0.0) * rect.width).round();
    let opacity = plot.opacity(category);
    for (index, series) in plot.spec.series.iter().enumerate() {
        let value = series.values.get(category).copied().unwrap_or(0.0);
        let end_x = rect.left + plot.scale.ratio(value) * rect.width;
        let length = if value == 0.0 {
            0.0
        } else {
            (end_x - zero).abs().max(MIN_BAR)
        };
        let y = top + index as f32 * (thick + GAP);
        let (x, end) = if value >= 0.0 {
            (zero, DataEnd::Right)
        } else {
            (zero - length, DataEnd::Left)
        };
        let color = palette::series_color(index, plot.dark).opacity(opacity);
        Mark {
            x,
            y,
            w: length,
            h: thick,
            color,
            end,
        }
        .paint(bounds, window);
        if plot.direct {
            let (tx, align) = if value >= 0.0 {
                (x + length + 6.0, TextAlign::Left)
            } else {
                (x - 6.0, TextAlign::Right)
            };
            let text = label(
                format_value(value),
                point(tx, y + thick / 2.0 - 8.0),
                ink.opacity(opacity),
            )
            .align(align);
            labels.push(text);
        }
    }
}
