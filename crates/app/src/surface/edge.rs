//! Rounded surfaces and the children along their edges.
//!
//! GPUI clips children to a rectangle, never to a parent's rounded shape:
//! `overflow_hidden` on a rounded sheet still lets a child's fill paint its
//! square corner over the sheet's round one. So a child that paints a fill
//! along a rounded surface's edge (a title bar, a tab bar, a footer, a
//! navigation column) takes the surface's radius on the corners it shares,
//! through [`EdgeOf::edge_of`]. Every rounded surface with such a child
//! goes through here, and `snapshot corner-checks` samples the corners.

use gpui_kit::{Pixels, Styled};

/// The side of a rounded surface a child runs along.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Edge {
    Top,
    Bottom,
    Left,
}

/// Rounds the corners a child shares with its rounded surface.
pub(crate) trait EdgeOf: Styled + Sized {
    #[must_use]
    fn edge_of(self, edge: Edge, radius: Pixels) -> Self {
        match edge {
            Edge::Top => self.rounded_tl(radius).rounded_tr(radius),
            Edge::Bottom => self.rounded_bl(radius).rounded_br(radius),
            Edge::Left => self.rounded_tl(radius).rounded_bl(radius),
        }
    }
}

impl<T: Styled> EdgeOf for T {}
