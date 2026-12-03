//! The space the editor and peeks may use before the deck needs it.

use gpui_kit::{Pixels, px};

use super::place;
use crate::theme::scale::{dock, typography};

/// Reserve the bar, padding, and the lines of status beneath the editor.
/// Actual card space is constrained by the laid-out composer.
const COMPOSER_CHROME: Pixels = px(134.);
/// A title, two rows of controls, and two lines explaining a blocked choice.
const CARD_CHROME: Pixels = px(126.);
const BODY_LINES: Pixels = px(4. * 19. + 2. * 17.);

/// An opened review shows at most twelve lines of the deck's reading text.
pub(in crate::composer) fn review_body() -> Pixels {
    typography::BODY.line_height * 12.
}

#[derive(Clone, Copy)]
pub(crate) struct Limits {
    pub(crate) editor_rows: usize,
    pub(crate) peek: Pixels,
}

impl Limits {
    pub(crate) fn new(area: Pixels, cards: usize) -> Self {
        const MAX_ROWS: usize = 6;
        if cards == 0 {
            return Self {
                editor_rows: MAX_ROWS,
                peek: px(0.),
            };
        }
        let free = area - COMPOSER_CHROME - CARD_CHROME - BODY_LINES;
        let preferred = dock::EDITOR_LINE * MAX_ROWS;
        let full_peek = place::room(cards);
        if free >= preferred + full_peek {
            return Self {
                editor_rows: MAX_ROWS,
                peek: full_peek,
            };
        }
        let rows = (f32::from(free) / f32::from(dock::EDITOR_LINE)).floor() as usize;
        Self {
            editor_rows: rows.clamp(1, MAX_ROWS),
            peek: px(0.),
        }
    }

    /// The decision of whether to show a disclosure uses a conservative
    /// estimate. The scroll viewport decides what actually fit.
    pub(crate) fn body_room(self, card_room: Pixels) -> Pixels {
        (card_room - CARD_CHROME)
            .max(typography::BODY.line_height)
            .min(review_body())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peeks_give_way_before_the_editor() {
        let roomy = Limits::new(px(600.), 2);
        assert_eq!(roomy.peek, place::ROOM);
        assert_eq!(roomy.editor_rows, 6);
        let without_peeks = Limits::new(px(500.), 2);
        assert_eq!(without_peeks.peek, px(0.));
        assert_eq!(without_peeks.editor_rows, 6);
        let shorter = Limits::new(px(450.), 2);
        assert_eq!(shorter.editor_rows, 3);
        let minimum = Limits::new(px(396.), 2);
        assert_eq!(minimum.editor_rows, 1);
    }
}
