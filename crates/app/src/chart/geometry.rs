//! Plot rectangles and filled marks shared by the bar and line plots.

use gpui_kit::{Bounds, Corners, Hsla, Pixels, Window, fill, point, px, size};

/// The plotted area inside a plot's bounds, in points relative to the bounds' origin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PlotRect {
    pub(crate) left: f32,
    pub(crate) top: f32,
    pub(crate) width: f32,
    pub(crate) height: f32,
}

impl PlotRect {
    pub(crate) fn right(self) -> f32 {
        self.left + self.width
    }

    pub(crate) fn bottom(self) -> f32 {
        self.top + self.height
    }

    pub(crate) fn contains(self, x: f32, y: f32) -> bool {
        x >= self.left && x <= self.right() && y >= self.top && y <= self.bottom()
    }
}

/// Radius of a bar's data end; the end on the baseline stays square.
pub(crate) const BAR_RADIUS: f32 = 3.0;

/// Which side of a bar is its data end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DataEnd {
    Top,
    Bottom,
    Left,
    Right,
    None,
}

/// A filled rectangle with an optionally rounded data end.
#[derive(Clone, Copy)]
pub(crate) struct Mark {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) w: f32,
    pub(crate) h: f32,
    pub(crate) color: Hsla,
    pub(crate) end: DataEnd,
}

impl Mark {
    pub(crate) fn paint(self, bounds: Bounds<Pixels>, window: &mut Window) {
        if self.w <= 0.0 || self.h <= 0.0 {
            return;
        }
        let radius = px(BAR_RADIUS.min(self.w / 2.0).min(self.h / 2.0));
        let zero = px(0.);
        let corners = match self.end {
            DataEnd::Top => Corners {
                top_left: radius,
                top_right: radius,
                bottom_left: zero,
                bottom_right: zero,
            },
            DataEnd::Bottom => Corners {
                top_left: zero,
                top_right: zero,
                bottom_left: radius,
                bottom_right: radius,
            },
            DataEnd::Right => Corners {
                top_left: zero,
                top_right: radius,
                bottom_left: zero,
                bottom_right: radius,
            },
            DataEnd::Left => Corners {
                top_left: radius,
                top_right: zero,
                bottom_left: radius,
                bottom_right: zero,
            },
            DataEnd::None => Corners::all(zero),
        };
        let mut quad = fill(
            Bounds::new(
                bounds.origin + point(px(self.x), px(self.y)),
                size(px(self.w), px(self.h)),
            ),
            self.color,
        );
        quad.corner_radii = corners;
        window.paint_quad(quad);
    }
}

/// A thin filled rectangle `[x, y, width, height]`, used for grid lines and baselines.
pub(crate) fn hairline(bounds: Bounds<Pixels>, at: [f32; 4], color: Hsla, window: &mut Window) {
    let [x, y, w, h] = at;
    window.paint_quad(fill(
        Bounds::new(bounds.origin + point(px(x), px(y)), size(px(w), px(h))),
        color,
    ));
}

/// Running bases of a stacked category: positive values grow up, negative ones down.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Stack {
    positive: f64,
    negative: f64,
}

impl Stack {
    /// The segment `(from, to)` that `value` occupies, advancing the matching base.
    pub(crate) fn push(&mut self, value: f64) -> (f64, f64) {
        let base = if value >= 0.0 {
            &mut self.positive
        } else {
            &mut self.negative
        };
        let from = *base;
        *base += value;
        (from, *base)
    }
}

/// Index of the last series with a value of the given sign in a stacked category, which
/// is the segment that gets the rounded data end.
pub(crate) fn outermost(values: impl Iterator<Item = f64>, positive: bool) -> Option<usize> {
    values
        .enumerate()
        .filter(|&(_, v)| if positive { v > 0.0 } else { v < 0.0 })
        .map(|(index, _)| index)
        .last()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stacks_positive_and_negative_values_apart() {
        let mut stack = Stack::default();
        assert_eq!(stack.push(2.0), (0.0, 2.0));
        assert_eq!(stack.push(-1.0), (0.0, -1.0));
        assert_eq!(stack.push(3.0), (2.0, 5.0));
        assert_eq!(stack.push(-2.0), (-1.0, -3.0));
    }

    #[test]
    fn rounds_only_the_outermost_segment() {
        assert_eq!(outermost([1.0, 2.0, 0.0].into_iter(), true), Some(1));
        assert_eq!(outermost([1.0, -2.0, 0.0].into_iter(), false), Some(1));
        assert_eq!(outermost([0.0, 0.0].into_iter(), true), None);
    }
}
