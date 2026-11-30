//! Engine-owned delegation state, independent of the caller's transport.

pub(crate) mod catalogue;
pub(crate) mod channel;
pub(crate) mod policy;
pub(crate) mod result;

use std::collections::{HashMap, HashSet};

use avcode_events::{DelegationId, DelegationReply, ThreadId, TurnId};
use avcode_storage::DelegationLedger;
use tokio::sync::mpsc;

use channel::{Caller, DelegationSender, Notice};

pub(crate) const GRANT: &str = "avcode:delegate";

pub(crate) struct ActiveTurn {
    pub turn: TurnId,
    pub cohort: TurnId,
}

pub(crate) struct Supervisor {
    pub sender: DelegationSender,
    pub inbox: mpsc::UnboundedReceiver<Notice>,
    pub roots: HashMap<ThreadId, DelegationLedger>,
    pub active: HashMap<ThreadId, ActiveTurn>,
    pub waiters: HashMap<DelegationId, Vec<Caller>>,
    pub ready: HashSet<ThreadId>,
    pub ledger_available: bool,
    pub unavailable_roots: HashSet<ThreadId>,
    pub unavailable_refusals: HashSet<(ThreadId, TurnId, String)>,
}

impl Supervisor {
    pub(crate) fn new() -> Self {
        let (sender, inbox) = mpsc::unbounded_channel();
        Self {
            sender,
            inbox,
            roots: HashMap::new(),
            active: HashMap::new(),
            waiters: HashMap::new(),
            ready: HashSet::new(),
            ledger_available: false,
            unavailable_roots: HashSet::new(),
            unavailable_refusals: HashSet::new(),
        }
    }

    pub(crate) fn resolve(&mut self, id: &DelegationId, result: &DelegationReply) {
        if let Some(waiters) = self.waiters.remove(id) {
            for reply in waiters {
                reply.send(result.clone());
            }
        }
    }

    pub(crate) fn all_callers_gone(&self, id: &DelegationId) -> bool {
        self.waiters
            .get(id)
            .is_some_and(|waiters| waiters.iter().all(Caller::withdrew))
    }
}
