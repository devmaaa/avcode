//! Where a card of the deck is drawn at its depth. The prototype scales a
//! card behind the front one about its top centre; GPUI cannot scale a
//! subtree, so a card behind is drawn narrower by the same share and moved
//! up by the same offset, with the prototype's opacity, and its peek strip
//! keeps its natural text size, whole and unclipped above the card in
//! front.

use gpui_kit::{Pixels, px};

use super::Depth;

/// The peek strip's height: what a card at depth 1 shows above the front.
pub(crate) const PEEK: Pixels = px(24.);
/// The room the deck keeps above the front card for the cards behind it,
/// and above a lone card.
pub(crate) const ROOM: Pixels = px(36.);
pub(crate) const ROOM_SINGLE: Pixels = px(4.);

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Placement {
    /// How far the card's top stands above the front card's top.
    pub(crate) lift: Pixels,
    /// How much narrower the card is on each side.
    pub(crate) inset: Pixels,
    pub(crate) opacity: f32,
    /// Its peek strip shows.
    pub(crate) peek: bool,
}

/// The placement of a card `width` wide at `depth`, raised while the
/// pointer is on it. A hidden card is not drawn.
pub(crate) fn place(depth: Depth, hovered: bool, width: Pixels) -> Option<Placement> {
    let (lift, scale, opacity, peek) = match (depth, hovered) {
        (Depth::Front, _) => (0., 1., 1., false),
        (Depth::Behind(1), false) => (24., 0.968, 0.96, true),
        (Depth::Behind(1), true) => (29., 0.974, 1., true),
        (Depth::Behind(_), false) => (34., 0.936, 0.84, false),
        (Depth::Behind(_), true) => (48., 0.946, 0.98, true),
        (Depth::Hidden, _) => return None,
    };
    Some(Placement {
        lift: px(lift),
        inset: width * ((1. - scale) / 2.),
        opacity,
        peek,
    })
}

/// The room above the front card for `cards` cards in the deck.
pub(crate) fn room(cards: usize) -> Pixels {
    if cards > 1 { ROOM } else { ROOM_SINGLE }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cards_behind_are_narrower_higher_and_fainter() {
        let width = px(680.);
        let cases = [
            (Depth::Front, false, Some((0., 0., 1., false))),
            (Depth::Front, true, Some((0., 0., 1., false))),
            (Depth::Behind(1), false, Some((24., 10.88, 0.96, true))),
            (Depth::Behind(1), true, Some((29., 8.84, 1., true))),
            (Depth::Behind(2), false, Some((34., 21.76, 0.84, false))),
            (Depth::Behind(2), true, Some((48., 18.36, 0.98, true))),
            (Depth::Hidden, false, None),
        ];
        for (depth, hovered, expected) in cases {
            let placed = place(depth, hovered, width).map(|placement| {
                (
                    f32::from(placement.lift),
                    (f32::from(placement.inset) * 100.).round() / 100.,
                    placement.opacity,
                    placement.peek,
                )
            });
            assert_eq!(placed, expected, "{depth:?} {hovered}");
        }
    }

    #[test]
    fn a_strip_at_depth_one_shows_whole_above_the_front_card() {
        let Some(first) = place(Depth::Behind(1), false, px(680.)) else {
            panic!("depth 1 is drawn");
        };
        assert!(first.lift >= PEEK);
        // A raised second card clears the first one's strip by a whole strip.
        let Some(second) = place(Depth::Behind(2), true, px(680.)) else {
            panic!("depth 2 is drawn");
        };
        assert!(second.lift - first.lift >= PEEK);
        assert!(room(3) >= first.lift);
        assert_eq!(room(1), ROOM_SINGLE);
    }
}
