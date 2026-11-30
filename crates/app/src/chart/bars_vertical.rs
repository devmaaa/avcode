//! Painting vertical bars: grid, baseline, bars, value labels and category labels.

use gpui_kit::base::plot::label::Text;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{App, Bounds, Hsla, Pixels, TextAlign, Window, point};

use super::bars::{BarsPlot, label};
use super::geometry::{DataEnd, Mark, Stack, hairline, outermost};
use super::layout;
use super::number::{format_tick, format_value, truncate_label};
use super::palette;

/// Space between bars of one group and between stacked segments.
const GAP: f32 = 2.0;
/// Smallest drawn height of a non-zero bar, so it never disappears.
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
    let y_of = |v: f64| rect.bottom() - plot.scale.ratio(v) * rect.height;
    let mut labels = Vec::new();
    if !plot.direct {
        let grid = palette::grid_color(theme.border, plot.dark);
        for &tick in &plot.scale.ticks {
            let y = y_of(tick);
            if tick != 0.0 {
                hairline(
                    bounds,
                    [rect.left, y.round(), rect.width, 1.0],
                    grid,
                    window,
                );
            }
            labels.push(
                label(format_tick(tick), point(rect.left - 8.0, y - 8.0), muted)
                    .align(TextAlign::Right),
            );
        }
    }
    let zero = y_of(0.0).round();
    if plot.spec.stacked {
        paint_stacked(plot, bounds, window);
    } else {
        paint_grouped(plot, bounds, window, &mut labels, theme.foreground);
    }
    hairline(
        bounds,
        [rect.left, zero - 0.5, rect.width, 1.0],
        palette::baseline_color(muted, plot.dark),
        window,
    );
    category_labels(plot, muted, &mut labels);
    labels
}

fn paint_stacked(plot: &BarsPlot, bounds: Bounds<Pixels>, window: &mut Window) {
    let rect = plot.rect;
    let count = plot.spec.labels.len().max(1);
    let slot = rect.width / count as f32;
    let bar = (slot * 0.56).clamp(4.0, 48.0);
    let y_of = |v: f64| rect.bottom() - plot.scale.ratio(v) * rect.height;
    for category in 0..count {
        let x = rect.left + slot * category as f32 + (slot - bar) / 2.0;
        let values = || {
            plot.spec
                .series
                .iter()
                .map(move |s| s.values.get(category).copied().unwrap_or(0.0))
        };
        let top_positive = outermost(values(), true);
        let top_negative = outermost(values(), false);
        let mut stack = Stack::default();
        for (index, value) in values().enumerate() {
            if value == 0.0 {
                continue;
            }
            let (from, to) = stack.push(value);
            let (a, b) = (y_of(from), y_of(to));
            let (top, bottom) = (a.min(b), a.max(b));
            let outer = Some(index) == top_positive || Some(index) == top_negative;
            let gap = if from == 0.0 { 0.0 } else { GAP };
            let (y, h) = if value > 0.0 {
                (top, bottom - top - gap)
            } else {
                (top + gap, bottom - top - gap)
            };
            Mark {
                x,
                y,
                w: bar,
                h: h.max(1.0),
                color: palette::series_color(index, plot.dark).opacity(plot.opacity(category)),
                end: match (outer, value > 0.0) {
                    (true, true) => DataEnd::Top,
                    (true, false) => DataEnd::Bottom,
                    _ => DataEnd::None,
                },
            }
            .paint(bounds, window);
        }
    }
}

fn paint_grouped(
    plot: &BarsPlot,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    labels: &mut Vec<Text>,
    ink: Hsla,
) {
    let rect = plot.rect;
    let count = plot.spec.labels.len().max(1);
    let slot = rect.width / count as f32;
    let n = plot.spec.series.len().max(1);
    let gaps = GAP * (n - 1) as f32;
    let widest = if n == 1 { 48.0 } else { 28.0 };
    let bar = ((slot * 0.64 - gaps) / n as f32).clamp(2.0, widest);
    let group = bar * n as f32 + gaps;
    let y_of = |v: f64| rect.bottom() - plot.scale.ratio(v) * rect.height;
    let zero = y_of(0.0).round();
    for category in 0..count {
        let opacity = plot.opacity(category);
        let left = rect.left + slot * category as f32 + (slot - group) / 2.0;
        for (index, series) in plot.spec.series.iter().enumerate() {
            let value = series.values.get(category).copied().unwrap_or(0.0);
            let x = left + index as f32 * (bar + GAP);
            let length = (y_of(value) - zero).abs();
            let length = if value == 0.0 {
                0.0
            } else {
                length.max(MIN_BAR)
            };
            let (y, end) = if value >= 0.0 {
                (zero - length, DataEnd::Top)
            } else {
                (zero, DataEnd::Bottom)
            };
            Mark {
                x,
                y,
                w: bar,
                h: length,
                color: palette::series_color(index, plot.dark).opacity(opacity),
                end,
            }
            .paint(bounds, window);
            if plot.direct {
                let ty = if value >= 0.0 {
                    y - 17.0
                } else {
                    y + length + 2.0
                };
                labels.push(
                    label(
                        format_value(value),
                        point(x + bar / 2.0, ty),
                        ink.opacity(0.85 * opacity),
                    )
                    .align(TextAlign::Center),
                );
            }
        }
    }
}

fn category_labels(plot: &BarsPlot, muted: Hsla, labels: &mut Vec<Text>) {
    let rect = plot.rect;
    let count = plot.spec.labels.len().max(1);
    let slot = rect.width / count as f32;
    let stride = layout::label_stride(count, rect.width, plot.shape.longest_label);
    let chars = ((slot * stride as f32 - 8.0) / layout::CHAR_WIDTH)
        .floor()
        .max(3.0) as usize;
    let below = if plot.direct && plot.scale.min < 0.0 {
        18.0
    } else {
        0.0
    };
    let y = rect.bottom() + below + 6.0;
    for (index, text) in plot.spec.labels.iter().enumerate().step_by(stride) {
        let x = rect.left + slot * (index as f32 + 0.5);
        let short = truncate_label(text, chars.min(layout::MAX_AXIS_LABEL_CHARS));
        labels.push(label(short, point(x, y), muted).align(TextAlign::Center));
    }
    if let Some(title) = &plot.spec.x_title {
        let at = point(
            rect.left + rect.width / 2.0,
            rect.bottom() + layout::AXIS_BAND + 2.0,
        );
        labels.push(label(title.clone(), at, muted).align(TextAlign::Center));
    }
}
