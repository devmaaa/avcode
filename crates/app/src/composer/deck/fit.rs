//! Whether a permission request fits its card whole, and how the card's
//! choices fold on a narrow deck.
//!
//! A request is shown whole in the card only when every field of its input
//! and the whole change are drawn at once: at their natural height, wrapped
//! and never cut, with nothing scrolled inside the card, and the drawn card
//! wholly inside the thread's area. Otherwise the card draws one line of it,
//! says so, and Allow waits until the person opens the full review.

use gpui_kit::{Bounds, Pixels, px};

use crate::thread::questions::DecisionId;

/// What the deck tells the card it draws in front, set each frame before
/// the card is drawn.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Frame {
    /// The card stands in the deck: its header carries the tuck control
    /// and its sheet tucks under the composer.
    pub(crate) deck: bool,
    /// The most the review may take in the card.
    pub(crate) room: Pixels,
    /// The choices keep their key caps.
    pub(crate) key_caps: bool,
    /// The decision the last frame measured wholly inside the thread's area.
    pub(crate) visible: Option<DecisionId>,
}

impl Default for Frame {
    fn default() -> Self {
        Self {
            deck: false,
            room: px(162.),
            key_caps: true,
            visible: None,
        }
    }
}

/// Whether a request drawn in `form` counts as all shown: drawn whole or
/// opened in full, and measured inside the thread's area by the last frame.
pub(crate) fn all_shown(form: Fit, frame: &Frame, id: &DecisionId, read_to_end: bool) -> bool {
    frame.visible.as_ref() == Some(id)
        && form != Fit::Line
        && (read_to_end || (!frame.deck && form == Fit::Whole))
}

/// Whether the card is waiting for its first measure: drawn in a form that
/// can show all of it, but not yet measured inside the area. It says
/// nothing then, and Allow waits.
pub(crate) fn measuring(form: Fit, frame: &Frame, id: &DecisionId) -> bool {
    form != Fit::Line && frame.visible.as_ref() != Some(id)
}

/// How the card draws a request's review.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fit {
    /// All of it, at its natural height.
    Whole,
    /// One line of it, with the way to the full review.
    Line,
    /// The full review the person opened: it may scroll inside the card.
    Full,
}

/// The review's form from its measured height (its wrapped lines at the
/// card's width), the room it has, and whether the person opened it.
pub(crate) fn fit(content: Pixels, room: Pixels, opened: bool) -> Fit {
    if opened {
        Fit::Full
    } else if content <= room {
        Fit::Whole
    } else {
        Fit::Line
    }
}

/// Whether a measured card lies wholly inside the thread's area: nothing of
/// it under the title row, past the window's edge or folded to nothing.
pub(crate) fn inside(card: Bounds<Pixels>, area: Bounds<Pixels>) -> bool {
    card.size.height > px(0.)
        && card.top() >= area.top()
        && card.bottom() <= area.bottom()
        && card.left() >= area.left()
        && card.right() <= area.right()
}

/// Whether a front card's choices moved between two measures. The deck
/// stands on the composer, so the choices sit on the card's bottom edge: a
/// card that grows or shrinks upward leaves them where they were; one whose
/// bottom or sides moved has moved them under the pointer.
pub(crate) fn moved(before: Bounds<Pixels>, after: Bounds<Pixels>) -> bool {
    before.bottom() != after.bottom()
        || before.left() != after.left()
        || before.right() != after.right()
}

/// At or below this card width the choices drop their key caps and
/// tighten, so the refusal at the far end is never cut.
pub(crate) const NARROW: Pixels = px(440.);

pub(crate) fn key_caps(card: Pixels) -> bool {
    card > NARROW
}

#[cfg(test)]
mod tests {
    use gpui_kit::{point, size};

    use super::*;

    #[test]
    fn a_review_fits_only_at_its_whole_height() {
        let cases = [
            (px(120.), px(162.), false, Fit::Whole),
            (px(162.), px(162.), false, Fit::Whole),
            (px(163.), px(162.), false, Fit::Line),
            // The checker's case: 400 points of input below a 162 point box.
            (px(562.), px(162.), false, Fit::Line),
            (px(562.), px(162.), true, Fit::Full),
            (px(20.), px(162.), true, Fit::Full),
        ];
        for (content, room, opened, expected) in cases {
            assert_eq!(fit(content, room, opened), expected, "{content:?} {room:?}");
        }
    }

    #[test]
    fn a_card_is_inside_only_when_all_of_it_is() {
        let area = Bounds::new(point(px(0.), px(44.)), size(px(800.), px(700.)));
        let card = |top: f32, height: f32| {
            Bounds::new(point(px(60.), px(top)), size(px(680.), px(height)))
        };
        let cases = [
            (card(500., 200.), true),
            // Its top under the title row.
            (card(20., 300.), false),
            // Running past the bottom of the area.
            (card(600., 200.), false),
            (card(500., 0.), false),
        ];
        for (drawn, expected) in cases {
            assert_eq!(inside(drawn, area), expected, "{drawn:?}");
        }
    }

    #[test]
    fn only_a_measured_whole_form_counts_as_all_shown() {
        use avcode_events::PermissionId;
        let id = DecisionId::Permission(PermissionId::new("a"));
        let other = DecisionId::Permission(PermissionId::new("b"));
        let seen = Frame {
            visible: Some(id.clone()),
            ..Frame::default()
        };
        let elsewhere = Frame {
            visible: Some(other),
            ..Frame::default()
        };
        let cases = [
            (Fit::Whole, &seen, true, false),
            (Fit::Full, &seen, true, false),
            (Fit::Line, &seen, false, false),
            (Fit::Whole, &elsewhere, false, true),
            (Fit::Whole, &Frame::default(), false, true),
            (Fit::Line, &Frame::default(), false, false),
        ];
        for (form, frame, shown, waiting) in cases {
            assert_eq!(
                all_shown(form, frame, &id, true),
                shown,
                "{form:?} {frame:?}"
            );
            assert_eq!(measuring(form, frame, &id), waiting, "{form:?} {frame:?}");
        }
        assert!(!all_shown(Fit::Full, &seen, &id, false));
    }

    #[test]
    fn only_a_move_of_the_bottom_or_sides_moves_the_choices() {
        let card = |top: f32, height: f32, left: f32| {
            Bounds::new(point(px(left), px(top)), size(px(680.), px(height)))
        };
        let at = card(400., 200., 60.);
        let cases = [
            (card(400., 200., 60.), false),
            // Taller or shorter upward: the choices stay on the composer.
            (card(380., 220., 60.), false),
            (card(450., 150., 60.), false),
            // The composer grew under it, or the deck moved sideways.
            (card(380., 200., 60.), true),
            (card(400., 230., 60.), true),
            (card(400., 200., 64.), true),
        ];
        for (after, expected) in cases {
            assert_eq!(moved(at, after), expected, "{after:?}");
        }
    }

    #[test]
    fn key_caps_leave_narrow_cards() {
        assert!(key_caps(px(441.)));
        assert!(!key_caps(px(440.)));
        assert!(!key_caps(px(380.)));
    }
}
