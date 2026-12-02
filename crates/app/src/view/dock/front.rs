//! The Decision Deck in the window: which card is in front, tucking and
//! untucking the deck, bringing a card to the front from its peek strip,
//! the pointer raising a card behind, and where the keyboard goes when a
//! request becomes the front card. A decision that is not the front card
//! is not shown: its settling time starts again when it comes back.

use gpui_kit::*;

use super::super::WorkspaceView;
use super::super::shell::Page;
use crate::composer::deck::{self, Card};
use crate::composer::dock;
use crate::thread_tab::ThreadTab;

impl WorkspaceView {
    pub(in crate::view) fn deck_decision_count(&self, tab: &ThreadTab) -> usize {
        if !tab.running() {
            return 0;
        }
        let copy = tab.copy.borrow();
        copy.decision_order(tab.history.is_current(copy.last_seq()))
            .len()
    }

    /// The deck's three drawable cards, the number of decisions it holds,
    /// and whether it draws its tucked bar.
    pub(in crate::view) fn deck_cards(&self, tab: &ThreadTab) -> (Vec<Card>, usize, bool) {
        let shelf = self.shown_shelf();
        let copy = tab.copy.borrow();
        let current = tab.history.is_current(copy.last_seq());
        let decisions = if tab.running() {
            copy.decision_order(current)
        } else {
            &[]
        };
        let count = decisions.len();
        let start = tab
            .conversation
            .decision_shown
            .as_ref()
            .and_then(|id| copy.decision_position(current, id))
            .filter(|&index| index < count)
            .unwrap_or(0);
        let tucked = deck::tucked(tab.conversation.deck_tucked, count, shelf.is_some());
        (deck::order(decisions, start, shelf), count, tucked)
    }

    /// The deck's front card and whether the deck is tucked.
    pub(in crate::view) fn deck_front(&self, tab: &ThreadTab) -> (Option<Card>, bool) {
        if self.visible_thread_index().is_none() {
            return (None, false);
        }
        let decision = super::super::permissions::selected_decision(tab).map(Card::Decision);
        let tucked = tab.native.is_none() && tab.conversation.deck_tucked && decision.is_some();
        if let Some(shelf) = self.shown_shelf() {
            (Some(Card::Shelf(shelf)), false)
        } else {
            (decision, tucked)
        }
    }

    pub(in crate::view) fn decision_is_front(
        &self,
        key: &super::super::permissions::DecisionKey,
    ) -> bool {
        self.visible_thread_index().is_some_and(|index| {
            let tab = &self.tabs[index];
            tab.info.id == key.thread
                && self.dock.measured.matches(tab)
                && self.decision_exposed(tab)
                && super::super::permissions::selected_decision(tab).as_ref() == Some(&key.id)
        })
    }

    pub(in crate::view) fn decision_exposed(&self, tab: &ThreadTab) -> bool {
        tab.native.is_some() || (!tab.conversation.deck_tucked && self.shown_shelf().is_none())
    }

    /// After the shown request is chosen: a request that has just become the
    /// front card takes the keyboard unless the person is typing a draft;
    /// a decision that is not in front (a shelf stands before it, or the
    /// deck is tucked) is no longer shown, and a front card that moved
    /// starts its settling time again.
    pub(in crate::view) fn sync_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.active_index() else {
            return;
        };
        if self.new_thread.draft.is_some() || self.shell.page == Page::Attention {
            return;
        }
        let thread = self.tabs[index].info.id.clone();
        let switched = self.dock.thread.as_ref() != Some(&thread);
        self.dock.thread = Some(thread);
        let (front, tucked) = self.deck_front(&self.tabs[index]);
        let native = self.tabs[index].native.is_some();
        let typing = !switched && self.input_is_focused(window, cx);
        let draft = !self.input.read(cx).value().trim().is_empty();
        let shown = match front {
            Some(Card::Decision(id)) if !tucked && !native => Some(id),
            _ => None,
        };
        let conversation = &mut self.tabs[index].conversation;
        let Some(shown) = shown else {
            conversation.dock_request = None;
            return;
        };
        if conversation.dock_request.as_ref() == Some(&shown) {
            return;
        }
        conversation.dock_request = Some(shown);
        if !dock::editor_keeps_focus(typing, draft) && (typing || switched) {
            self.conversation.permission_focus.focus(window, cx);
        }
    }

    /// Before the shown request is chosen: a front card whose choices moved
    /// under the pointer in the last frame is shown afresh, so it settles
    /// again where it now is. Done first, so the card is never left undrawn.
    pub(in crate::view) fn restart_moved_card(&mut self) {
        if !self.dock.measured.take_restart() {
            return;
        }
        if let Some(thread) = self.active.clone() {
            self.permissions.thread.invalidate(&thread);
        }
    }

    pub(in crate::view) fn set_deck_tucked(&mut self, tucked: bool) {
        if let Some(index) = self.active_index() {
            self.tabs[index].conversation.deck_tucked = tucked;
        }
    }

    /// The front card's ⌄ and Esc in it: the deck folds into its bar and the
    /// editor takes the keyboard; the draft stays where it was.
    pub(crate) fn tuck_deck(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_deck_tucked(true);
        self.dock.hovered = None;
        self.focus_input(window, cx);
        cx.notify();
    }

    /// The tucked bar: the deck opens again, its front card taking the
    /// keyboard. Its settling time starts again first.
    pub(crate) fn untuck_deck(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_deck_tucked(false);
        self.conversation.permission_focus.focus(window, cx);
        cx.notify();
    }

    /// ⌘⇧A: the waiting decisions come to the front, out of the bar and
    /// from behind an open shelf.
    pub(crate) fn bring_decisions_front(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_shelf();
        self.untuck_deck(window, cx);
    }

    /// A peek strip: its card comes to the front. It answers nothing.
    pub(crate) fn promote_card(
        &mut self,
        card: &Card,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self.active_index() else {
            return;
        };
        let Card::Decision(id) = card else {
            return;
        };
        self.tabs[index].conversation.decision_shown = Some(id.clone());
        self.load_decision_history(index);
        self.dock.hovered = None;
        self.bring_decisions_front(window, cx);
    }

    /// The pointer on a card behind the front one raises it.
    pub(crate) fn hover_deck_card(&mut self, card: &Card, over: bool, cx: &mut Context<Self>) {
        let hovered = if over {
            Some(card.clone())
        } else if self.dock.hovered.as_ref() == Some(card) {
            None
        } else {
            return;
        };
        if self.dock.hovered != hovered {
            self.dock.hovered = hovered;
            cx.notify();
        }
    }
}
