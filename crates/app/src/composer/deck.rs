//! The Decision Deck, decided as data: the cards it holds and their order
//! (an open shelf in front, then the waiting requests with the shown one
//! first), the depth each card is drawn at, whether it is tucked, which
//! keys may reach the front card, and how much room the thread keeps clear
//! under its last line for each state of the dock.

pub(crate) mod agents;
pub(crate) mod fit;
pub(crate) mod layout;
pub(crate) mod place;

use gpui_kit::{Pixels, px};

use super::dock::shelf::Shelf;
use crate::thread::questions::DecisionId;

/// One card of the deck.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Card {
    /// A waiting permission request or question request.
    Decision(DecisionId),
    /// A shelf of the Constructor Dock, opened from the composer's bar.
    Shelf(Shelf),
}

/// The deck's cards, front first: the open shelf, then the decisions from
/// the shown one on, in the order they arrived and wrapping round, as the
/// pager walks them.
pub(crate) fn order(decisions: &[DecisionId], start: usize, shelf: Option<Shelf>) -> Vec<Card> {
    shelf
        .map(Card::Shelf)
        .into_iter()
        .chain(
            decisions[start..]
                .iter()
                .chain(&decisions[..start])
                .cloned()
                .map(Card::Decision),
        )
        .take(3)
        .collect()
}

/// Where a card is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Depth {
    /// The one card that takes input.
    Front,
    /// Behind the front card, first or second: only its peek strip shows,
    /// and the strip only brings it to the front.
    Behind(u8),
    /// Fourth and later, and every card while the deck is tucked.
    Hidden,
}

/// The depth of the card at `index` of [`order`].
pub(crate) fn depth(index: usize, tucked: bool) -> Depth {
    match index {
        _ if tucked => Depth::Hidden,
        0 => Depth::Front,
        1 => Depth::Behind(1),
        2 => Depth::Behind(2),
        _ => Depth::Hidden,
    }
}

/// Whether the deck is drawn tucked: only waiting decisions tuck, and an
/// open shelf always stands in front of them.
pub(crate) fn tucked(asked: bool, decisions: usize, shelf_open: bool) -> bool {
    asked && decisions > 0 && !shelf_open
}

/// The room the dock keeps over the thread, by what persists in it. A
/// shelf is transient and never counts, so opening one moves nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reserve {
    /// No decision waits: the composer alone.
    Composer,
    /// Decisions wait, tucked into the bar above the composer.
    Tucked,
    /// Decisions wait in the open deck.
    Deck,
}

pub(crate) fn reserve(decisions: usize, tucked: bool) -> Reserve {
    match (decisions, tucked) {
        (0, _) => Reserve::Composer,
        (_, true) => Reserve::Tucked,
        (_, false) => Reserve::Deck,
    }
}

/// Clear space between the thread's last line and the composer's top.
const CLEARANCE: Pixels = px(15.);
/// The thread's padding under its last line, so it scrolls clear above the
/// dock: `dock` is the drawn height of the composer and everything under
/// it (the deck and shelves aside).
pub(crate) fn bottom_padding(reserve: Reserve, dock: Pixels, deck_height: Pixels) -> Pixels {
    dock + CLEARANCE
        + match reserve {
            Reserve::Composer => px(0.),
            Reserve::Tucked => crate::theme::scale::deck::BAR - crate::theme::scale::deck::BAR_TUCK,
            Reserve::Deck => deck_height,
        }
}

/// What ⌘1, ⌘2 and ⌘3 may do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AnswerKey {
    /// The front card is a decision: the request's own keys decide.
    Front,
    /// A shelf is in front: the key is the shelf's, never a decision's.
    Shelf,
    /// The decisions are tucked: nothing answers.
    Swallow,
}

pub(crate) fn answer_key(front: Option<&Card>, tucked: bool) -> AnswerKey {
    match front {
        Some(Card::Shelf(_)) => AnswerKey::Shelf,
        _ if tucked => AnswerKey::Swallow,
        _ => AnswerKey::Front,
    }
}

/// How many decisions wait, in words for the tucked bar.
pub(crate) fn waiting_words(count: usize) -> String {
    if count == 1 {
        "1 decision waiting".into()
    } else {
        format!("{count} decisions waiting")
    }
}

#[cfg(test)]
mod tests {
    use avcode_events::{PermissionId, QuestionId};

    use super::*;

    fn permission(id: &str) -> DecisionId {
        DecisionId::Permission(PermissionId::new(id))
    }

    #[test]
    fn the_shelf_leads_and_the_shown_decision_follows() {
        let queue = [
            permission("a"),
            DecisionId::Question(QuestionId("b".into())),
            permission("c"),
        ];
        let cards = |start, shelf| order(&queue, start, shelf);
        let decision = |index: usize| Card::Decision(queue[index].clone());
        assert_eq!(cards(0, None), vec![decision(0), decision(1), decision(2)]);
        assert_eq!(cards(2, None), vec![decision(2), decision(0), decision(1)]);
        assert_eq!(
            cards(1, Some(Shelf::Agents)),
            vec![Card::Shelf(Shelf::Agents), decision(1), decision(2),]
        );
        assert_eq!(
            order(&[], 0, Some(Shelf::Mode)),
            vec![Card::Shelf(Shelf::Mode)]
        );
        assert!(order(&[], 0, None).is_empty());
    }

    #[test]
    fn three_cards_show_and_tucking_hides_them_all() {
        let cases = [
            (0, false, Depth::Front),
            (1, false, Depth::Behind(1)),
            (2, false, Depth::Behind(2)),
            (3, false, Depth::Hidden),
            (9, false, Depth::Hidden),
            (0, true, Depth::Hidden),
            (1, true, Depth::Hidden),
        ];
        for (index, tucked, expected) in cases {
            assert_eq!(depth(index, tucked), expected, "{index} {tucked}");
        }
    }

    #[test]
    fn only_waiting_decisions_tuck() {
        assert!(tucked(true, 2, false));
        assert!(!tucked(true, 0, false));
        assert!(!tucked(true, 2, true));
        assert!(!tucked(false, 2, false));
    }

    #[test]
    fn the_padding_follows_the_dock_state_and_never_a_shelf() {
        // The prototype's composer with its 14 point margin is 99 high.
        let dock = px(99.);
        let cases = [
            (0, false, Reserve::Composer, px(114.)),
            (0, true, Reserve::Composer, px(114.)),
            (2, true, Reserve::Tucked, px(144.)),
            (1, false, Reserve::Deck, px(346.)),
        ];
        for (decisions, tucked, kind, padding) in cases {
            let state = reserve(decisions, tucked);
            assert_eq!(state, kind, "{decisions} {tucked}");
            assert_eq!(
                bottom_padding(state, dock, px(232.)),
                padding,
                "{decisions} {tucked}"
            );
        }
        // A taller composer keeps the same clearance above it.
        assert_eq!(
            bottom_padding(Reserve::Composer, px(140.), px(232.)),
            px(155.)
        );
    }

    #[test]
    fn keys_reach_only_the_front_decision() {
        let decision = Card::Decision(permission("a"));
        let shelf = Card::Shelf(Shelf::Harness);
        let cases = [
            (Some(&decision), false, AnswerKey::Front),
            (Some(&decision), true, AnswerKey::Swallow),
            (Some(&shelf), false, AnswerKey::Shelf),
            (Some(&shelf), true, AnswerKey::Shelf),
            (None, false, AnswerKey::Front),
        ];
        for (front, tucked, expected) in cases {
            assert_eq!(answer_key(front, tucked), expected, "{front:?} {tucked}");
        }
    }

    #[test]
    fn the_tucked_bar_counts_in_words() {
        assert_eq!(waiting_words(1), "1 decision waiting");
        assert_eq!(waiting_words(2), "2 decisions waiting");
    }
}
