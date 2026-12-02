//! Local reading position and disclosures, independent of the thread log.

use std::cell::{Cell, RefCell};
use std::collections::{HashSet, VecDeque};
use std::rc::Rc;

use super::{delegation::command::Commands, search::Search};

#[derive(Default)]
pub(crate) struct Position {
    pub(crate) expanded_activity: Rc<RefCell<HashSet<usize>>>,
    pub(crate) focused_item: Rc<Cell<Option<usize>>>,
    pub(crate) drawn_elapsed_second: Cell<Option<u64>>,
    pub(crate) new_reply: Rc<Cell<bool>>,
    pub(crate) decision_shown: Option<crate::thread::questions::DecisionId>,
    pub(crate) last_pruned_permissions: Option<avcode_events::Seq>,
    pub(crate) delegation_preview: Option<usize>,
    pub(crate) decision_jump: Option<crate::thread::questions::DecisionId>,
    pub(crate) delegation_commands: Commands,
    pub(crate) search: Search,
    /// The person tucked the Decision Deck into its bar over the composer.
    pub(crate) deck_tucked: bool,
    /// The request the deck's front was last decided for.
    pub(crate) dock_request: Option<crate::thread::questions::DecisionId>,
    /// What the deck tells the card it draws in front this frame.
    pub(crate) deck_frame: RefCell<crate::composer::deck::fit::Frame>,
    /// What the dock last drew of a waiting request's review, by the card
    /// or the strip: the permission rule's "shown" fact.
    pub(crate) presented: Rc<
        Cell<
            Option<(
                avcode_events::PermissionId,
                crate::permission::allow_rule::Presented,
            )>,
        >,
    >,
    pub(crate) open_items: Disclosures,
    pub(crate) open_groups: Disclosures,
}

/// Remember recently opened rows by their saved sequence when they leave
/// the loaded window. A disclosure stores only its address.
#[derive(Default)]
pub(crate) struct Disclosures(VecDeque<avcode_events::Seq>);

impl Disclosures {
    pub(crate) fn set(&mut self, seq: avcode_events::Seq, open: bool) {
        self.0.retain(|&known| known != seq);
        if open {
            const REMEMBERED: usize = 256;
            if self.0.len() == REMEMBERED {
                self.0.pop_front();
            }
            self.0.push_back(seq);
        }
    }

    pub(crate) fn sequences(&self) -> impl Iterator<Item = avcode_events::Seq> + '_ {
        self.0.iter().copied()
    }
}
