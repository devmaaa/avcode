//! Bar charts (vertical or horizontal, single, grouped or stacked) on the plot library's
//! `Plot` trait: hover, cross band and tooltip come from the library, marks are ours.
//!
//! When every bar carries its own value label the value axis and its grid are left out:
//! the numbers are on the bars, and the baseline is enough.

use std::sync::Arc;

use gpui_kit::base::plot::label::{Text, measure_text_width};
use gpui_kit::base::plot::{Plot, PlotElement, PlotHover, PlotLabel, TooltipState};
use gpui_kit::component::plot::tooltip::{CrossLine, Tooltip};
use gpui_kit::{
    AnyElement, App, Bounds, ElementId, IntoElement, Pixels, Point, SharedString, Window, point, px,
};

use super::bars_horizontal;
use super::bars_vertical;
use super::geometry::PlotRect;
use super::layout::{self, BarOrientation, Shape};
use super::number::{format_tick, format_value, format_value_with_unit, truncate_label};
use super::palette;
use super::scale::NiceScale;
use super::spec::ChartSpec;
use crate::theme::scale::typography;

/// Opacity of the categories that are not hovered or selected.
const DIMMED: f32 = 0.45;

pub(crate) struct BarsPlot {
    id: ElementId,
    pub(super) spec: Arc<ChartSpec>,
    pub(super) shape: Shape,
    pub(super) scale: NiceScale,
    pub(super) dark: bool,
    pub(super) orientation: BarOrientation,
    pub(super) direct: bool,
    pub(super) rect: PlotRect,
    hovered: Option<usize>,
    hover_progress: f32,
    selected: Option<usize>,
}

impl BarsPlot {
    pub(crate) fn new(
        id: ElementId,
        spec: Arc<ChartSpec>,
        dark: bool,
        selected: Option<usize>,
    ) -> Self {
        let scale = bar_scale(&spec);
        Self {
            id,
            shape: Shape::of(&spec),
            spec,
            scale,
            dark,
            orientation: BarOrientation::Vertical,
            direct: false,
            rect: PlotRect {
                left: 0.0,
                top: 0.0,
                width: 0.0,
                height: 0.0,
            },
            hovered: None,
            hover_progress: 0.0,
            selected,
        }
    }

    /// Opacity of category `index`: full unless another category is hovered or selected.
    pub(super) fn opacity(&self, index: usize) -> f32 {
        let (active, progress) = match (self.hovered, self.selected) {
            (Some(hovered), _) => (hovered, self.hover_progress),
            (None, Some(selected)) => (selected, 1.0),
            (None, None) => return 1.0,
        };
        if active == index {
            1.0
        } else {
            1.0 - DIMMED * progress
        }
    }

    fn layout_rect(&self, bounds: Bounds<Pixels>, window: &mut Window) -> PlotRect {
        let w = bounds.size.width.as_f32();
        let h = bounds.size.height.as_f32();
        let axis_title = if self.shape.x_title {
            layout::AXIS_TITLE_BAND
        } else {
            0.0
        };
        match self.orientation {
            BarOrientation::Vertical => {
                let left = if self.direct {
                    0.0
                } else {
                    widest_tick(&self.scale, window) + 8.0
                };
                let top = if self.direct { 18.0 } else { 6.0 };
                // Value labels under negative bars need their own line above the categories.
                let below = if self.direct && self.scale.min < 0.0 {
                    18.0
                } else {
                    0.0
                };
                PlotRect {
                    left,
                    top,
                    width: (w - left).max(40.0),
                    height: (h - top - below - layout::AXIS_BAND - axis_title).max(20.0),
                }
            }
            BarOrientation::Horizontal => {
                let left = (widest_row_label(&self.spec, window) + 12.0).min(w * 0.38);
                let right = if self.direct {
                    widest_value(&self.spec, window) + 8.0
                } else {
                    4.0
                };
                let bottom = if self.direct { 0.0 } else { layout::AXIS_BAND } + axis_title;
                PlotRect {
                    left,
                    top: 0.0,
                    width: (w - left - right).max(40.0),
                    height: (h - bottom).max(20.0),
                }
            }
        }
    }
}

impl IntoElement for BarsPlot {
    type Element = PlotElement<Self>;

    fn into_element(self) -> Self::Element {
        PlotElement::new(self)
    }
}

impl Plot for BarsPlot {
    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn prepaint(
        &mut self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        _: &mut App,
    ) -> Vec<AnyElement> {
        let width = bounds.size.width.as_f32();
        self.orientation = layout::bar_orientation(&self.shape, width);
        self.direct = layout::direct_bar_labels(&self.shape, self.orientation, width);
        if self.direct {
            self.scale = tight_scale(&self.scale, &self.spec);
        }
        self.rect = self.layout_rect(bounds, window);
        Vec::new()
    }

    fn hover(&mut self, hover: Option<&PlotHover>, _: &mut Window, _: &mut App) {
        self.hovered = hover.map(|h| h.state().index);
        self.hover_progress = hover.map_or(0.0, PlotHover::progress);
    }

    fn tooltip_state(
        &self,
        position: Point<Pixels>,
        _: Bounds<Pixels>,
        _: &App,
    ) -> Option<TooltipState> {
        let count = self.spec.labels.len();
        let rect = self.rect;
        let (x, y) = (position.x.as_f32(), position.y.as_f32());
        if count == 0 || !rect.contains(x, y) {
            return None;
        }
        let (along, start, extent) = match self.orientation {
            BarOrientation::Vertical => (x, rect.left, rect.width),
            BarOrientation::Horizontal => (y, rect.top, rect.height),
        };
        let slot = extent / count as f32;
        let index = (((along - start) / slot).floor().max(0.0) as usize).min(count - 1);
        let center = start + slot * (index as f32 + 0.5);
        let anchor = match self.orientation {
            BarOrientation::Vertical => point(px(center), px(rect.top)),
            BarOrientation::Horizontal => point(px(rect.left), px(center)),
        };
        Some(TooltipState::new(index, anchor, Vec::new()))
    }

    fn tooltip(
        &self,
        state: &TooltipState,
        cursor: Point<Pixels>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut App,
    ) -> Option<AnyElement> {
        let label = self.spec.labels.get(state.index)?;
        let rect = self.rect;
        let count = self.spec.labels.len().max(1) as f32;
        let cross = match self.orientation {
            BarOrientation::Vertical => CrossLine::new(state.cross_line)
                .band(px(rect.width / count * 0.9))
                .span(rect.top, rect.height),
            BarOrientation::Horizontal => CrossLine::new(state.cross_line)
                .horizontal()
                .band(px(rect.height / count * 0.9))
                .h_span(rect.left, rect.width),
        };
        let unit = self.spec.unit.as_deref();
        let mut tip = Tooltip::new(cursor, bounds.size)
            .cross_line(cross)
            .title(label.clone());
        let mut total = 0.0;
        for (index, series) in self.spec.series.iter().enumerate() {
            let value = series.values.get(state.index).copied().unwrap_or(0.0);
            total += value;
            let color = palette::series_color(index, self.dark);
            tip = tip.row(
                color,
                series.name.clone(),
                format_value_with_unit(value, unit),
            );
        }
        if self.spec.stacked {
            tip = tip.plain_row("Total", format_value_with_unit(total, unit));
        }
        Some(tip.into_any_element())
    }

    fn paint(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let labels = match self.orientation {
            BarOrientation::Vertical => bars_vertical::paint(self, bounds, window, cx),
            BarOrientation::Horizontal => bars_horizontal::paint(self, bounds, window, cx),
        };
        PlotLabel::new(labels).paint(&bounds, window, cx);
    }
}

/// A label at `origin` in the chart's small text size.
pub(super) fn label(
    text: impl Into<SharedString>,
    origin: Point<f32>,
    color: gpui_kit::Hsla,
) -> Text {
    Text::new(text, origin, color).font_size(typography::SMALL.size)
}

/// Value domain of a bar chart: always includes zero; stacked charts use their sums.
pub(crate) fn bar_scale(spec: &ChartSpec) -> NiceScale {
    let (mut low, mut high) = (0.0_f64, 0.0_f64);
    if spec.stacked {
        for index in 0..spec.labels.len() {
            let values = spec
                .series
                .iter()
                .map(|s| s.values.get(index).copied().unwrap_or(0.0));
            let (pos, neg) =
                values.fold(
                    (0.0, 0.0),
                    |(p, n), v| if v >= 0.0 { (p + v, n) } else { (p, n + v) },
                );
            high = high.max(pos);
            low = low.min(neg);
        }
    } else {
        for &value in spec.series.iter().flat_map(|s| s.values.iter()) {
            low = low.min(value);
            high = high.max(value);
        }
    }
    NiceScale::compute(low, high, true, 5)
}

/// With a label on every bar no axis is drawn, so the domain hugs the data and zero
/// instead of rounding up to a tick: the tallest bar uses the whole height.
pub(crate) fn tight_scale(nice: &NiceScale, spec: &ChartSpec) -> NiceScale {
    let values = spec.series.iter().flat_map(|s| s.values.iter().copied());
    let (low, high) = values.fold((0.0_f64, 0.0_f64), |(l, h), v| (l.min(v), h.max(v)));
    if (high - low).abs() < f64::EPSILON {
        return nice.clone();
    }
    NiceScale {
        min: low,
        max: high,
        ticks: Vec::new(),
    }
}

fn widest_tick(scale: &NiceScale, window: &mut Window) -> f32 {
    scale
        .ticks
        .iter()
        .map(|&tick| {
            measure_text_width(
                &SharedString::from(format_tick(tick)),
                typography::SMALL.size,
                window,
            )
        })
        .fold(12.0, f32::max)
}

fn widest_row_label(spec: &ChartSpec, window: &mut Window) -> f32 {
    spec.labels
        .iter()
        .map(|l| {
            let short = truncate_label(l, layout::MAX_ROW_LABEL_CHARS);
            measure_text_width(&SharedString::from(short), typography::SMALL.size, window)
        })
        .fold(24.0, f32::max)
}

fn widest_value(spec: &ChartSpec, window: &mut Window) -> f32 {
    spec.series
        .iter()
        .flat_map(|s| s.values.iter())
        .map(|&v| {
            measure_text_width(
                &SharedString::from(format_value(v)),
                typography::SMALL.size,
                window,
            )
        })
        .fold(12.0, f32::max)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chart::parse::parse;

    #[test]
    fn bar_scales_include_zero_and_stack_sums() {
        let grouped = parse(
            r#"{"kind":"bar","labels":["a","b"],"series":[{"values":[3,-2]},{"values":[4,1]}]}"#,
        )
        .expect("bar");
        let scale = bar_scale(&grouped);
        assert!(scale.min <= -2.0 && scale.max >= 4.0);
        let stacked = parse(r#"{"kind":"bar","stacked":true,"labels":["a"],"series":[{"values":[3]},{"values":[4]}]}"#).expect("bar");
        let scale = bar_scale(&stacked);
        assert_eq!(scale.min, 0.0);
        assert!(scale.max >= 7.0);
    }
}
