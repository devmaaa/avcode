//! The curved connector in front of a delegated child thread: a line down
//! from the parent's mark that turns into the child's row (╰), and runs on
//! to the next sibling when the child is not the last one (├). It is the
//! ink at a sixth of its strength (an eighth in dark), 1.2 wide.
//!
//! Each connector covers its own row's line and nothing else, so two
//! siblings' lines meet end to end and never overlap into a darker dot
//! ([`Span::of`]).

use gpui_kit::*;

use crate::theme::scale::icon;

/// The connector's box, as in the design: 12 wide, the stem 1 in from its
/// left, a turn of 4 into the line's middle and on to the box's end.
const WIDTH: Pixels = px(12.);
const STEM: Pixels = px(1.);
const BEND: Pixels = px(4.);
/// The stroke (1.2px).
const STROKE: Pixels = px(1.2);

#[derive(Clone, Copy)]
pub(super) struct Connector {
    /// Where the stem stands, from the row's left edge.
    pub(super) stem: Pixels,
    /// The row's line: its top inside the row and its height.
    pub(super) top: Pixels,
    pub(super) line: Pixels,
    pub(super) last: bool,
    pub(super) color: Rgba,
    pub(super) dark: bool,
}

/// The vertical runs of one connector inside its line: the stem from the
/// line's top, and where the turn starts and ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Span {
    pub(super) stem_end: Pixels,
    pub(super) turn_start: Pixels,
    pub(super) middle: Pixels,
}

impl Span {
    /// A last child's stem stops where its turn starts; any other runs the
    /// whole line, so the next sibling's stem starts where this one ends.
    pub(super) fn of(line: Pixels, last: bool) -> Self {
        let middle = line / 2.;
        let turn_start = middle - BEND;
        Self {
            stem_end: if last { turn_start } else { line },
            turn_start,
            middle,
        }
    }
}

pub(super) fn connector(spec: Connector) -> impl IntoElement {
    let Connector {
        stem,
        top,
        line,
        last,
        color,
        dark,
    } = spec;
    let color = color.alpha(if dark { 0.13 } else { 0.16 });
    let span = Span::of(line, last);
    canvas(
        |_, _, _| {},
        move |bounds: Bounds<Pixels>, (), window: &mut Window, _: &mut App| {
            let origin = bounds.origin;
            let x = origin.x + STEM;
            let mut path = PathBuilder::stroke(STROKE);
            path.move_to(point(x, origin.y));
            path.line_to(point(x, origin.y + span.stem_end));
            path.move_to(point(x, origin.y + span.turn_start));
            path.curve_to(
                point(x + BEND, origin.y + span.middle),
                point(x, origin.y + span.middle),
            );
            path.line_to(point(origin.x + WIDTH, origin.y + span.middle));
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
        },
    )
    .absolute()
    .top(top)
    .left(stem - STEM)
    .h(line)
    .w(WIDTH)
}

/// Where a child's stem stands: under its parent's status mark.
pub(super) fn stem_under_mark(parent_left: Pixels, parent_pad: Pixels) -> Pixels {
    parent_left + parent_pad + icon::SM / 2.
}

#[cfg(test)]
mod tests {
    use super::{Span, px};

    #[test]
    fn siblings_meet_end_to_end_and_the_last_stops_at_its_turn() {
        let line = px(28.);
        let open = Span::of(line, false);
        // The stem runs from the line's top (0) to its end: the next row's
        // stem starts at its own top, the same point, so nothing overlaps.
        assert_eq!(open.stem_end, line);
        assert_eq!(open.middle, px(14.));
        assert_eq!(open.turn_start, px(10.));
        let last = Span::of(line, true);
        assert_eq!(last.stem_end, px(10.));
    }
}
