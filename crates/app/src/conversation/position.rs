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
    pub(crate) delegation_preview: Option<usize>,
    pub(crate) decision_jump: Option<crate::thread::questions::DecisionId>,
    pub(crate) delegation_commands: Commands,
    pub(crate) search: Search,
}
