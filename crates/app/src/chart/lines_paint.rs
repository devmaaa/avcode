//! Painting line and area charts: grid, baseline, fills, strokes, points and labels.

use gpui_kit::base::plot::label::Text;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    App, Bounds, Corners, Hsla, PathBuilder, Pixels, Point, TextAlign, Window, fill, point, px,
    size,
};

use super::bars::label;
use super::geometry::hairline;
use super::layout;
use super::lines::LinesPlot;
use super::number::{format_tick, format_value_with_unit, truncate_label};
use super::palette;

const STROKE: f32 = 2.0;
/// Points are drawn on every value only while there are this few of them...
const MAX_DOTTED_POINTS: usize = 12;
/// ...and this few series; past that the dots crowd the lines.
const MAX_DOTTED_SERIES: usize = 4;
/// Area fills overlap into mud past this many series; then areas draw as lines.
const MAX_FILLED_SERIES: usize = 3;

pub(super) fn paint(
    plot: &LinesPlot,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &App,
) -> Vec<Text> {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let rect = plot.rect;
    let grid = palette::grid_color(theme.border, plot.dark);
    let mut labels = Vec::new();
    for &tick in &plot.scale.ticks {
        let y = plot.y_at(tick).round();
        if tick != 0.0 {
            hairline(bounds, [rect.left, y, rect.width, 1.0], grid, window);
        }
        labels.push(
            label(format_tick(tick), point(rect.left - 10.0, y - 8.0), muted)
                .align(TextAlign::Right),
        );
    }
    if plot.scale.min <= 0.0 && plot.scale.max >= 0.0 {
        let zero = plot.y_at(0.0).round();
        hairline(
            bounds,
            [rect.left, zero - 0.5, rect.width, 1.0],
            palette::baseline_color(muted, plot.dark),
            window,
        );
    }
    paint_series(plot, bounds, theme.background, window);
    if plot.hovered.is_none()
        && let Some(selected) = plot.selected.filter(|&s| s < plot.spec.labels.len())
    {
        selection_marker(
            plot,
            selected,
            bounds,
            (theme.ring, theme.background),
            window,
        );
    }
    category_labels(plot, muted, &mut labels);
    if let [series] = plot.spec.series.as_slice()
        && let [value] = series.values.as_slice()
    {
        let text = format_value_with_unit(*value, plot.spec.unit.as_deref());
        let at = point(plot.x_at(0), plot.y_at(*value) - 24.0);
        labels.push(label(text, at, theme.foreground).align(TextAlign::Center));
    }
    labels
}

fn paint_series(plot: &LinesPlot, bounds: Bounds<Pixels>, background: Hsla, window: &mut Window) {
    let count = plot.spec.labels.len();
    let floor = plot.y_at(plot.scale.min.max(0.0).min(plot.scale.max));
    let series_count = plot.spec.series.len();
    let fill_alpha = if series_count == 1 { 0.16 } else { 0.1 };
    let filled = plot.is_area() && series_count <= MAX_FILLED_SERIES;
    let dotted = count <= MAX_DOTTED_POINTS && series_count <= MAX_DOTTED_SERIES;
    for (index, series) in plot.spec.series.iter().enumerate() {
        let color = palette::series_color(index, plot.dark);
        let points: Vec<Point<Pixels>> = series
            .values
            .iter()
            .enumerate()
            .map(|(i, &v)| bounds.origin + point(px(plot.x_at(i)), px(plot.y_at(v))))
            .collect();
        if filled && points.len() > 1 {
            area(
                &points,
                bounds.origin.y + px(floor),
                color.opacity(fill_alpha),
                window,
            );
        }
        if points.len() > 1 {
            stroke(&points, color, window);
        }
        if dotted || points.len() == 1 {
            let radius = if points.len() == 1 { 4.5 } else { 3.0 };
            points
                .iter()
                .for_each(|&at| dot(at, radius, color, background, window));
        }
    }
}

fn area(points: &[Point<Pixels>], floor: Pixels, color: Hsla, window: &mut Window) {
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return;
    };
    let mut path = PathBuilder::fill();
    path.move_to(point(first.x, floor));
    points.iter().for_each(|&at| path.line_to(at));
    path.line_to(point(last.x, floor));
    path.close();
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

fn stroke(points: &[Point<Pixels>], color: Hsla, window: &mut Window) {
    let Some((first, rest)) = points.split_first() else {
        return;
    };
    let mut path = PathBuilder::stroke(px(STROKE));
    path.move_to(*first);
    rest.iter().for_each(|&at| path.line_to(at));
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

/// A filled point with a ring of the background around it, so crossing lines stay apart.
fn dot(center: Point<Pixels>, radius: f32, color: Hsla, ring: Hsla, window: &mut Window) {
    for (r, c) in [(radius + 1.5, ring), (radius, color)] {
        let mut quad = fill(
            Bounds::new(center - point(px(r), px(r)), size(px(r * 2.0), px(r * 2.0))),
            c,
        );
        quad.corner_radii = Corners::all(px(r));
        window.paint_quad(quad);
    }
}

fn selection_marker(
    plot: &LinesPlot,
    index: usize,
    bounds: Bounds<Pixels>,
    inks: (Hsla, Hsla),
    window: &mut Window,
) {
    let (ring, background) = inks;
    let rect = plot.rect;
    let x = plot.x_at(index);
    hairline(
        bounds,
        [x - 0.5, rect.top, 1.0, rect.height],
        ring.opacity(0.6),
        window,
    );
    for (s, series) in plot.spec.series.iter().enumerate() {
        let value = series.values.get(index).copied().unwrap_or(0.0);
        let at = bounds.origin + point(px(x), px(plot.y_at(value)));
        dot(
            at,
            4.0,
            palette::series_color(s, plot.dark),
            background,
            window,
        );
    }
}

fn category_labels(plot: &LinesPlot, muted: Hsla, labels: &mut Vec<Text>) {
    let rect = plot.rect;
    let count = plot.spec.labels.len();
    let stride = layout::label_stride(count, rect.width, plot.shape.longest_label);
    let y = rect.bottom() + 6.0;
    for (index, text) in plot.spec.labels.iter().enumerate() {
        let last = index + 1 == count;
        // The last label shows when it is not too close to the previous shown one.
        let show = index % stride == 0 || (last && (count - 1) % stride > stride / 2);
        if !show {
            continue;
        }
        let align = match (count, index) {
            (1, _) => TextAlign::Center,
            (_, 0) => TextAlign::Left,
            _ if last => TextAlign::Right,
            _ => TextAlign::Center,
        };
        let short = truncate_label(text, layout::MAX_AXIS_LABEL_CHARS);
        labels.push(label(short, point(plot.x_at(index), y), muted).align(align));
    }
    if let Some(title) = &plot.spec.x_title {
        let at = point(
            rect.left + rect.width / 2.0,
            rect.bottom() + layout::AXIS_BAND + 2.0,
        );
        labels.push(label(title.clone(), at, muted).align(TextAlign::Center));
    }
}
