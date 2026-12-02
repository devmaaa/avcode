//! Local reading position and disclosures, independent of the thread log.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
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
}
