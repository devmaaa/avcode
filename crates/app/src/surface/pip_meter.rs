//! The Pip Meter: a row of small pips that shows a level out of a few, such
//! as reasoning effort (●●○○). The level is always said in words beside it;
//! the pips only make the step visible at a glance.

use gpui_kit::component::h_flex;
use gpui_kit::*;

use crate::theme::scale::radius;

/// One pip (4px) and the space between pips (2.5px).
const PIP: Pixels = px(4.);
const PIP_GAP: Pixels = px(2.5);
use crate::theme::tokens::Palette;

#[derive(Debug, IntoElement)]
pub(crate) struct PipMeter {
    level: Option<usize>,
    total: usize,
}

impl PipMeter {
    /// A meter of `total` pips with `level` lit (zero-based), or none lit.
    #[must_use]
    pub(crate) fn new(level: Option<usize>, total: usize) -> Self {
        Self { level, total }
    }
}

/// Which pips are lit: every pip up to and including the level.
pub(crate) fn lit(level: Option<usize>, total: usize) -> Vec<bool> {
    (0..total)
        .map(|pip| level.is_some_and(|level| pip <= level))
        .collect()
}

impl RenderOnce for PipMeter {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = Palette::of(cx);
        let off = palette
            .text
            .primary
            .alpha(if palette.dark { 0.24 } else { 0.18 });
        h_flex()
            .flex_none()
            .gap(PIP_GAP)
            .children(lit(self.level, self.total).into_iter().map(|on| {
                div().size(PIP).rounded(radius::PILL).bg(if on {
                    palette.text.primary
                } else {
                    off
                })
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::lit;

    #[test]
    fn lights_up_to_the_level() {
        assert_eq!(lit(None, 4), [false; 4]);
        assert_eq!(lit(Some(0), 4), [true, false, false, false]);
        assert_eq!(lit(Some(2), 4), [true, true, true, false]);
        assert_eq!(lit(Some(9), 3), [true; 3]);
    }
}
