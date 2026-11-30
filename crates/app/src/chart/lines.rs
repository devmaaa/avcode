//! Line and area charts on the plot library's `Plot` trait: hover, crosshair, dots and
//! tooltip come from the library, the strokes, fills and axes are ours.

use std::sync::Arc;

use gpui_kit::base::plot::label::measure_text_width;
use gpui_kit::base::plot::{Plot, PlotElement, PlotHover, PlotLabel, TooltipState};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::plot::tooltip::{CrossLine, Dot, Tooltip};
use gpui_kit::{
    AnyElement, App, Bounds, ElementId, IntoElement, Pixels, Point, SharedString, Window, point, px,
};

use super::geometry::PlotRect;
use super::layout::{self, Shape};
use super::lines_paint;
use super::number::{format_tick, format_value_with_unit};
use super::palette;
use super::scale::NiceScale;
use super::spec::{ChartKind, ChartSpec};
use crate::theme::scale::typography;

pub(crate) struct LinesPlot {
    id: ElementId,
    pub(super) spec: Arc<ChartSpec>,
    pub(super) shape: Shape,
    pub(super) scale: NiceScale,
    pub(super) dark: bool,
    pub(super) rect: PlotRect,
    pub(super) hovered: Option<usize>,
    pub(super) selected: Option<usize>,
}

impl LinesPlot {
    pub(crate) fn new(
        id: ElementId,
        spec: Arc<ChartSpec>,
        dark: bool,
        selected: Option<usize>,
    ) -> Self {
        Self {
            id,
            shape: Shape::of(&spec),
            scale: line_scale(&spec),
            spec,
            dark,
            rect: PlotRect {
                left: 0.0,
                top: 0.0,
                width: 0.0,
                height: 0.0,
            },
            hovered: None,
            selected,
        }
    }

    pub(super) fn is_area(&self) -> bool {
        self.spec.kind == ChartKind::Area
    }

    pub(super) fn x_at(&self, index: usize) -> f32 {
        let count = self.spec.labels.len();
        if count <= 1 {
            self.rect.left + self.rect.width / 2.0
        } else {
            self.rect.left + self.rect.width * index as f32 / (count - 1) as f32
        }
    }

    pub(super) fn y_at(&self, value: f64) -> f32 {
        self.rect.bottom() - self.scale.ratio(value) * self.rect.height
    }
}

impl IntoElement for LinesPlot {
    type Element = PlotElement<Self>;

    fn into_element(self) -> Self::Element {
        PlotElement::new(self)
    }
}

impl Plot for LinesPlot {
    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn prepaint(
        &mut self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        _: &mut App,
    ) -> Vec<AnyElement> {
        let widest = self
            .scale
            .ticks
            .iter()
            .map(|&t| {
                measure_text_width(
                    &SharedString::from(format_tick(t)),
                    typography::SMALL.size,
                    window,
                )
            })
            .fold(12.0, f32::max);
        let w = bounds.size.width.as_f32();
        let h = bounds.size.height.as_f32();
        let left = widest + 10.0;
        let axis_title = if self.shape.x_title {
            layout::AXIS_TITLE_BAND
        } else {
            0.0
        };
        self.rect = PlotRect {
            left,
            top: 8.0,
            width: (w - left - 4.0).max(40.0),
            height: (h - 8.0 - layout::AXIS_BAND - axis_title).max(20.0),
        };
        Vec::new()
    }

    fn hover(&mut self, hover: Option<&PlotHover>, _: &mut Window, _: &mut App) {
        self.hovered = hover.map(|h| h.state().index);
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
        if count == 0
            || x < rect.left - 8.0
            || x > rect.right() + 8.0
            || y < rect.top
            || y > rect.bottom()
        {
            return None;
        }
        let index = if count == 1 {
            0
        } else {
            let ratio = ((x - rect.left) / rect.width).clamp(0.0, 1.0);
            ((ratio * (count - 1) as f32).round() as usize).min(count - 1)
        };
        let at = self.x_at(index);
        let dots = self
            .spec
            .series
            .iter()
            .map(|s| {
                point(
                    px(at),
                    px(self.y_at(s.values.get(index).copied().unwrap_or(0.0))),
                )
            })
            .collect();
        Some(TooltipState::new(index, point(px(at), px(rect.top)), dots))
    }

    fn tooltip(
        &self,
        state: &TooltipState,
        cursor: Point<Pixels>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        let label = self.spec.labels.get(state.index)?;
        let background = cx.theme().background;
        let dots: Vec<Dot> = state
            .dots
            .iter()
            .enumerate()
            .map(|(index, &at)| {
                Dot::new(at)
                    .size(px(8.))
                    .fill(palette::series_color(index, self.dark))
                    .stroke(background)
                    .halo(px(16.))
            })
            .collect();
        let unit = self.spec.unit.as_deref();
        let mut tip = Tooltip::new(cursor, bounds.size)
            .cross_line(CrossLine::new(state.cross_line).span(self.rect.top, self.rect.height))
            .dots(dots)
            .title(label.clone());
        for (index, series) in self.spec.series.iter().enumerate() {
            let value = series.values.get(state.index).copied().unwrap_or(0.0);
            tip = tip.row(
                palette::series_color(index, self.dark),
                series.name.clone(),
                format_value_with_unit(value, unit),
            );
        }
        Some(tip.into_any_element())
    }

    fn paint(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let labels = lines_paint::paint(self, bounds, window, cx);
        PlotLabel::new(labels).paint(&bounds, window, cx);
    }
}

/// Value domain of a line chart: areas and charts whose low is near zero start at zero;
/// others zoom to their data so a change of a few percent stays visible.
pub(crate) fn line_scale(spec: &ChartSpec) -> NiceScale {
    let values = spec.series.iter().flat_map(|s| s.values.iter().copied());
    let (low, high) = values.fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), v| {
        (l.min(v), h.max(v))
    });
    if !low.is_finite() || !high.is_finite() {
        return NiceScale::compute(0.0, 1.0, true, 5);
    }
    let flat = (high - low).abs() < f64::EPSILON;
    let include_zero = spec.kind == ChartKind::Area || flat || (low >= 0.0 && low <= high * 0.35);
    NiceScale::compute(low, high, include_zero, 5)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chart::parse::parse;

    #[test]
    fn line_scales_zoom_unless_near_zero_or_area() {
        let zoomed = parse(r#"{"kind":"line","labels":["a","b"],"series":[{"values":[90,100]}]}"#)
            .expect("line");
        assert!(line_scale(&zoomed).min > 0.0);
        let near = parse(r#"{"kind":"line","labels":["a","b"],"series":[{"values":[3,100]}]}"#)
            .expect("line");
        assert_eq!(line_scale(&near).min, 0.0);
        let area = parse(r#"{"kind":"area","labels":["a","b"],"series":[{"values":[90,100]}]}"#)
            .expect("area");
        assert_eq!(line_scale(&area).min, 0.0);
        let negative = parse(r#"{"kind":"line","labels":["a","b"],"series":[{"values":[-5,10]}]}"#)
            .expect("line");
        assert!(line_scale(&negative).min <= -5.0);
    }
}
