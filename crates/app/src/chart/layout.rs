//! Pure layout rules: orientation, label thinning and the height of every part.
//!
//! The rules, stated once (all sizes in points, `width` is the reply column's width):
//! - A bar chart turns horizontal when asked, when it has more than 12 categories,
//!   when a label is longer than 14 characters, or when a category's slot would be
//!   narrower than 40 points (64 for grouped bars). Horizontal bars never rotate text.
//! - Category labels under a vertical axis are thinned to every n-th one so that no
//!   two touch; labels are cut at 16 characters there, 24 beside horizontal bars and
//!   in legends; the full label is always in the hover and the copied table.
//! - A vertical plot is `0.32 × width` tall, kept within 168–248, plus 20 for an axis
//!   title; a line with a single point is 120 tall and a chart of zeros 72. A horizontal plot is one row per category (26 for one series, 10 per bar
//!   plus 12 for grouped ones) and the value axis when bars carry no labels, kept within 40–520; past that rows shrink and their
//!   labels thin out.
//! - A pie (160 across) sits beside its legend from 460 points up and above it below.
//! - Stat tiles share a row evenly, at least 132 points each, and wrap.

use super::spec::{ChartKind, ChartSpec};

pub(crate) const MAX_AXIS_LABEL_CHARS: usize = 16;
pub(crate) const MAX_ROW_LABEL_CHARS: usize = 24;
pub(crate) const MAX_LEGEND_LABEL_CHARS: usize = 24;
const MAX_VERTICAL_CATEGORIES: usize = 12;
const MAX_VERTICAL_LABEL_CHARS: usize = 14;

/// Approximate advance of one character of 12-point interface text.
pub(crate) const CHAR_WIDTH: f32 = 6.6;
/// Width reserved left of a vertical plot for value ticks.
pub(crate) const VALUE_GUTTER: f32 = 40.0;

pub(crate) const TITLE_LINE: f32 = 22.0;
pub(crate) const META_LINE: f32 = 18.0;
pub(crate) const HEADER_GAP: f32 = 2.0;
pub(crate) const BODY_GAP: f32 = 10.0;
pub(crate) const AXIS_BAND: f32 = 22.0;
pub(crate) const AXIS_TITLE_BAND: f32 = 20.0;

pub(crate) const PIE_BREAKPOINT: f32 = 460.0;
pub(crate) const LEGEND_ROW: f32 = 22.0;
pub(crate) const TILE_MIN_WIDTH: f32 = 132.0;
pub(crate) const TILE_GAP: f32 = 24.0;
pub(crate) const TILE_HEIGHT: f32 = 48.0;
pub(crate) const TILE_ROW_GAP: f32 = 14.0;

/// What the layout needs to know about a chart; built from a description or guessed
/// from a fence that is still streaming.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Shape {
    pub(crate) kind: Option<ChartKind>,
    pub(crate) labels: usize,
    pub(crate) series: usize,
    pub(crate) tiles: usize,
    pub(crate) longest_label: usize,
    pub(crate) horizontal: bool,
    pub(crate) stacked: bool,
    pub(crate) title: bool,
    pub(crate) meta: bool,
    pub(crate) x_title: bool,
    /// Every value is zero: there is nothing to scale, only a baseline to show.
    pub(crate) all_zero: bool,
}

impl Shape {
    pub(crate) fn of(spec: &ChartSpec) -> Self {
        let legend = spec.series.len() > 1
            && matches!(
                spec.kind,
                ChartKind::Bar | ChartKind::Line | ChartKind::Area
            );
        let axis_note =
            spec.y_title.is_some() || spec.unit.is_some() && !matches!(spec.kind, ChartKind::Stats);
        Self {
            kind: Some(spec.kind),
            labels: spec.labels.len(),
            series: spec.series.len(),
            tiles: spec.tiles.len(),
            longest_label: spec
                .labels
                .iter()
                .map(|l| l.chars().count())
                .max()
                .unwrap_or(0),
            horizontal: spec.horizontal,
            stacked: spec.stacked,
            title: spec.title.is_some(),
            meta: spec.subtitle.is_some() || axis_note || legend,
            x_title: spec.x_title.is_some(),
            all_zero: !spec.series.is_empty()
                && spec
                    .series
                    .iter()
                    .all(|s| s.values.iter().all(|&v| v == 0.0)),
        }
    }
}

/// Resolved bar chart orientation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BarOrientation {
    Vertical,
    Horizontal,
}

/// Whether a bar chart draws vertical bars or turns horizontal (see the module rules).
pub(crate) fn bar_orientation(shape: &Shape, width: f32) -> BarOrientation {
    let categories = shape.labels.max(1);
    let grouped = shape.series > 1 && !shape.stacked;
    let min_slot = if grouped { 64.0 } else { 40.0 };
    let slot = (width - VALUE_GUTTER) / categories as f32;
    if shape.horizontal
        || categories > MAX_VERTICAL_CATEGORIES
        || shape.longest_label > MAX_VERTICAL_LABEL_CHARS
        || slot < min_slot
    {
        BarOrientation::Horizontal
    } else {
        BarOrientation::Vertical
    }
}

/// Show every n-th category label so that labels of `label_chars` characters never touch.
pub(crate) fn label_stride(count: usize, plot_width: f32, label_chars: usize) -> usize {
    if count <= 1 || plot_width <= 0.0 {
        return 1;
    }
    let chars = label_chars.clamp(2, MAX_AXIS_LABEL_CHARS);
    let needed = chars as f32 * CHAR_WIDTH + 14.0;
    let fits = ((plot_width / needed).floor() as usize).max(1);
    count.div_ceil(fits).max(1)
}

/// Whether value labels fit at the end of each bar.
pub(crate) fn direct_bar_labels(shape: &Shape, orientation: BarOrientation, width: f32) -> bool {
    if shape.stacked || shape.labels == 0 {
        return false;
    }
    match orientation {
        BarOrientation::Horizontal => shape.series <= 2 && horizontal_pitch(shape, width).1 == 1,
        BarOrientation::Vertical => {
            let slot = (width - VALUE_GUTTER) / shape.labels as f32;
            match shape.series {
                1 => slot >= 44.0,
                2 => slot >= 84.0,
                _ => false,
            }
        }
    }
}

const MAX_HORIZONTAL_PLOT: f32 = 520.0;

/// Row pitch of a horizontal bar chart and the stride its row labels are thinned to.
pub(crate) fn horizontal_pitch(shape: &Shape, _width: f32) -> (f32, usize) {
    let bars = if shape.stacked {
        1
    } else {
        shape.series.clamp(1, 6)
    };
    let wanted = if bars == 1 {
        26.0
    } else {
        10.0 * bars as f32 + 12.0
    };
    let rows = shape.labels.max(1) as f32;
    let room = MAX_HORIZONTAL_PLOT - AXIS_BAND;
    if rows * wanted <= room {
        return (wanted, 1);
    }
    let pitch = room / rows;
    (pitch, (16.0 / pitch).ceil().max(1.0) as usize)
}

/// Height of the plotted area (the part under the header) at `width`.
pub(crate) fn body_height(shape: &Shape, width: f32) -> f32 {
    let axis_title = if shape.x_title { AXIS_TITLE_BAND } else { 0.0 };
    match shape.kind {
        Some(ChartKind::Stats) => stats_height(shape.tiles, width),
        Some(ChartKind::Pie | ChartKind::Donut) => pie_height(shape.labels, width),
        Some(ChartKind::Bar) if bar_orientation(shape, width) == BarOrientation::Horizontal => {
            let (pitch, _) = horizontal_pitch(shape, width);
            let axis = if direct_bar_labels(shape, BarOrientation::Horizontal, width) {
                0.0
            } else {
                AXIS_BAND
            };
            (shape.labels.max(1) as f32 * pitch + axis).clamp(40.0, MAX_HORIZONTAL_PLOT)
                + axis_title
        }
        Some(ChartKind::Line | ChartKind::Area) if shape.labels <= 1 => 120.0 + axis_title,
        Some(ChartKind::Bar | ChartKind::Line | ChartKind::Area) if shape.all_zero => {
            72.0 + axis_title
        }
        _ => (width * 0.32).clamp(168.0, 248.0) + axis_title,
    }
}

/// Height of the title and the muted line under it.
pub(crate) fn header_height(shape: &Shape) -> f32 {
    match (shape.title, shape.meta) {
        (true, true) => TITLE_LINE + HEADER_GAP + META_LINE,
        (true, false) => TITLE_LINE,
        (false, true) => META_LINE,
        (false, false) => 0.0,
    }
}

/// Height of the whole chart block: header, gap, body.
pub(crate) fn block_height(shape: &Shape, width: f32) -> f32 {
    let header = header_height(shape);
    let gap = if header > 0.0 { BODY_GAP } else { 0.0 };
    header + gap + body_height(shape, width)
}

/// Tiles per row for a stat row at `width`.
pub(crate) fn tiles_per_row(tiles: usize, width: f32) -> usize {
    let fits = ((width + TILE_GAP) / (TILE_MIN_WIDTH + TILE_GAP)).floor() as usize;
    fits.clamp(1, tiles.max(1))
}

fn stats_height(tiles: usize, width: f32) -> f32 {
    let rows = tiles.max(1).div_ceil(tiles_per_row(tiles, width)) as f32;
    rows * TILE_HEIGHT + (rows - 1.0) * TILE_ROW_GAP
}

/// Diameter of a pie or donut.
pub(crate) const RING_SIZE: f32 = 160.0;
/// Gap between a pie and its legend, beside it or under it.
pub(crate) const RING_GAP: f32 = 24.0;
/// Narrowest legend beside a pie; below `PIE_BREAKPOINT` the legend wraps under it.
pub(crate) const PIE_LEGEND_MIN: f32 = PIE_BREAKPOINT - RING_SIZE - RING_GAP;
/// Widest legend beside a pie, so a value stays near its name on a wide reply.
pub(crate) const PIE_LEGEND_MAX: f32 = 360.0;

fn pie_height(slices: usize, width: f32) -> f32 {
    let legend = slices.max(1) as f32 * LEGEND_ROW;
    if width < PIE_BREAKPOINT {
        RING_SIZE + RING_GAP + legend
    } else {
        RING_SIZE.max(legend)
    }
}

/// Guess a chart's shape from the part of its description that has arrived so far,
/// so the placeholder can take the height the finished chart will most likely have.
pub(crate) fn guess_shape(partial: &str) -> Shape {
    let kind = ["stats", "donut", "pie", "area", "line", "bar"]
        .into_iter()
        .find(|kind| partial.contains(&format!("\"{kind}\"")))
        .and_then(ChartKind::parse);
    let labels = closed_array(partial, "\"labels\"").map_or(0, count_items);
    let longest_label = closed_array(partial, "\"labels\"").map_or(0, |body| {
        body.split(',')
            .map(|item| item.trim().trim_matches('"').chars().count())
            .max()
            .unwrap_or(0)
    });
    let series = partial.matches("\"values\"").count().max(1);
    let has = |key: &str| partial.contains(&format!("\"{key}\""));
    Shape {
        kind: kind.or(Some(ChartKind::Bar)),
        labels: labels.max(if kind == Some(ChartKind::Bar) { 3 } else { 6 }),
        series,
        tiles: partial.matches("\"label\"").count().max(1),
        longest_label,
        horizontal: partial.contains("\"horizontal\":true")
            || partial.contains("\"horizontal\": true"),
        stacked: partial.contains("\"stacked\":true") || partial.contains("\"stacked\": true"),
        title: has("title"),
        // Bar, line and area charts nearly always carry a unit or a legend line; the
        // guess assumes it so the chart does not grow when that field arrives.
        meta: has("subtitle")
            || has("unit")
            || has("y_title")
            || matches!(
                kind,
                None | Some(ChartKind::Bar | ChartKind::Line | ChartKind::Area)
            ),
        x_title: has("x_title"),
        all_zero: false,
    }
}

fn closed_array<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let start = text.find(key)? + key.len();
    let rest = text.get(start..)?;
    let open = rest.find('[')? + 1;
    let close = rest.find(']')?;
    rest.get(open..close)
}

fn count_items(body: &str) -> usize {
    if body.trim().is_empty() {
        0
    } else {
        body.matches("\",").count() + 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chart::parse::parse;

    fn shape(json: &str) -> Shape {
        Shape::of(&parse(json).expect("valid chart"))
    }

    fn bars(count: usize, label: &str) -> String {
        format!(
            r#"{{"kind":"bar","labels":[{}],"series":[{{"values":[{}]}}]}}"#,
            (0..count)
                .map(|i| format!(r#""{label}{i}""#))
                .collect::<Vec<_>>()
                .join(","),
            (0..count).map(|_| "5").collect::<Vec<_>>().join(",")
        )
    }

    #[test]
    fn bars_turn_horizontal_by_the_stated_rule() {
        let few = shape(&bars(3, "C"));
        assert_eq!(bar_orientation(&few, 400.0), BarOrientation::Vertical);
        assert_eq!(bar_orientation(&few, 750.0), BarOrientation::Vertical);
        assert_eq!(
            bar_orientation(&shape(&bars(13, "C")), 750.0),
            BarOrientation::Horizontal
        );
        assert_eq!(
            bar_orientation(&shape(&bars(3, "a-very-long-name")), 750.0),
            BarOrientation::Horizontal
        );
        assert_eq!(
            bar_orientation(&shape(&bars(10, "C")), 400.0),
            BarOrientation::Horizontal
        );
        let asked =
            shape(r#"{"kind":"bar","horizontal":true,"labels":["a"],"series":[{"values":[1]}]}"#);
        assert_eq!(bar_orientation(&asked, 750.0), BarOrientation::Horizontal);
    }

    #[test]
    fn labels_thin_out_on_narrow_plots() {
        assert_eq!(label_stride(5, 680.0, 5), 1);
        let narrow = label_stride(20, 330.0, 3);
        let wide = label_stride(20, 700.0, 3);
        assert!(narrow > wide, "{narrow} vs {wide}");
        assert!(wide >= 1);
        // The thinned labels fit: each shown label gets at least its own width.
        for (count, width, chars) in [(20, 330.0, 3), (40, 700.0, 8), (200, 700.0, 4)] {
            let stride = label_stride(count, width, chars);
            let shown = count.div_ceil(stride) as f32;
            assert!(
                shown * chars as f32 * CHAR_WIDTH <= width,
                "{count} {width} {chars}"
            );
        }
    }

    #[test]
    fn heights_stay_within_the_stated_ranges() {
        for width in [330.0, 700.0, 1000.0] {
            let line = shape(r#"{"kind":"line","labels":["a","b"],"series":[{"values":[1,2]}]}"#);
            let h = body_height(&line, width);
            assert!((168.0..=248.0).contains(&h), "{h}");
        }
        let zeros = shape(r#"{"kind":"bar","labels":["a","b"],"series":[{"values":[0,0]}]}"#);
        assert_eq!(body_height(&zeros, 700.0), 72.0);
        let one =
            shape(r#"{"kind":"bar","horizontal":true,"labels":["a"],"series":[{"values":[1]}]}"#);
        assert_eq!(body_height(&one, 700.0), 40.0);
        let forty = shape(&bars(40, "Item "));
        assert_eq!(body_height(&forty, 700.0), 520.0);
        assert!(horizontal_pitch(&forty, 700.0).1 >= 2);
    }

    #[test]
    fn stat_tiles_and_pies_follow_the_width() {
        assert_eq!(tiles_per_row(4, 330.0), 2);
        assert_eq!(tiles_per_row(4, 700.0), 4);
        assert_eq!(tiles_per_row(1, 700.0), 1);
        let pie = Shape {
            kind: Some(ChartKind::Pie),
            labels: 5,
            ..Shape::default()
        };
        assert!(body_height(&pie, 330.0) > body_height(&pie, 700.0));
    }

    #[test]
    fn a_streaming_guess_matches_the_finished_chart() {
        let json = r#"{"kind":"bar","title":"Build","unit":"s","horizontal":true,"labels":["Cold","Incremental","Cached"],"series":[{"name":"Before","values":[8.4,1.2,0.4]},{"name":"After","values":[3.1,0.6,0.2]}]}"#;
        let finished = shape(json);
        let cut = json.find("\"After\"").unwrap_or(json.len());
        let guessed = guess_shape(&json[..cut + 20]);
        for width in [330.0, 700.0] {
            assert_eq!(
                block_height(&guessed, width),
                block_height(&finished, width)
            );
        }
    }
}
