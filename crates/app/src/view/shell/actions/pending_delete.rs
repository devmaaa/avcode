//! Deletions confirmed and not yet decided. From confirmation until the
//! thread list itself shows the outcome, every thread in the subtree is
//! being deleted: its composer is closed and says so, so nothing can be
//! typed into a draft the deletion would take. The outcome is the list's,
//! not a receipt's, because the event stream can drop a removal while it
//! keeps the receipt:
//! - the thread is gone (its removal arrived, or a list no longer has it);
//! - or a list asked for after a refusal still has it: the thread stays.
//!
//! A success receipt with the thread still listed releases nothing; it asks
//! for a list. Past the writer's bound without an outcome, the composer says
//! that avcode has not confirmed the deletion yet and offers Check again.

use std::collections::HashSet;

use avcode_events::{RequestId, ThreadId};

#[derive(Default)]
pub(in crate::view) struct Deletions {
    pending: Vec<Pending>,
    /// A receipt arrived while a list was out: ask again when it lands.
    wants_list: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Receipt {
    Completed,
    Refused,
}

struct Pending {
    /// Names this deletion while its drafts are being saved.
    wait: RequestId,
    /// The engine's request, once sent.
    request: Option<RequestId>,
    receipt: Option<Receipt>,
    /// The list asked for after the receipt, which decides the outcome.
    list: Option<RequestId>,
    /// The bound passed with no outcome: the composer says so.
    unconfirmed: bool,
    threads: HashSet<ThreadId>,
}

/// What a list decided for one deletion.
#[derive(Debug, PartialEq, Eq)]
pub(in crate::view) enum Outcome {
    /// Refused, and the list still has the thread: it stays.
    Stays,
    /// Still undecided after a success receipt: the list keeps the thread.
    Unconfirmed,
}

impl Deletions {
    pub(in crate::view) fn begin(
        &mut self,
        wait: RequestId,
        threads: impl IntoIterator<Item = ThreadId>,
    ) {
        self.pending.push(Pending {
            wait,
            request: None,
            receipt: None,
            list: None,
            unconfirmed: false,
            threads: threads.into_iter().collect(),
        });
    }

    /// The thread is being deleted: its composer is closed.
    pub(in crate::view) fn includes(&self, thread: &ThreadId) -> bool {
        self.find(thread).is_some()
    }

    /// The deletion of `thread` has no outcome past the bound.
    pub(in crate::view) fn unconfirmed(&self, thread: &ThreadId) -> bool {
        self.find(thread).is_some_and(|pending| pending.unconfirmed)
    }

    fn find(&self, thread: &ThreadId) -> Option<&Pending> {
        self.pending
            .iter()
            .find(|pending| pending.threads.contains(thread))
    }

    /// Still waiting for its drafts to be saved, not yet sent.
    pub(in crate::view) fn waiting(&self, wait: RequestId) -> bool {
        self.pending
            .iter()
            .any(|pending| pending.wait == wait && pending.request.is_none())
    }

    pub(in crate::view) fn sent(&mut self, wait: RequestId, request: RequestId) {
        if let Some(pending) = self.by_wait(wait) {
            pending.request = Some(request);
        }
    }

    fn by_wait(&mut self, wait: RequestId) -> Option<&mut Pending> {
        self.pending.iter_mut().find(|pending| pending.wait == wait)
    }

    /// Not sent after all: the composers are given back.
    pub(in crate::view) fn abandon(&mut self, wait: RequestId) {
        self.pending.retain(|pending| pending.wait != wait);
    }

    /// The bound passed: a deletion still without an outcome says so.
    /// Whether one did.
    pub(in crate::view) fn bound_passed(&mut self, wait: RequestId) -> bool {
        match self.by_wait(wait) {
            Some(pending) if pending.request.is_some() => {
                pending.unconfirmed = true;
                true
            }
            _ => false,
        }
    }

    /// The engine stopped: no receipt will come, and only a list after a
    /// restart can decide. Every sent deletion says it is unconfirmed.
    pub(in crate::view) fn engine_stopped(&mut self) {
        for pending in &mut self.pending {
            pending.unconfirmed = true;
        }
    }

    /// A receipt for `request`, success or refusal. It decides nothing by
    /// itself: whether it was a deletion's, and a list is now wanted.
    pub(in crate::view) fn receipt(&mut self, request: RequestId, refused: bool) -> bool {
        let Some(pending) = self
            .pending
            .iter_mut()
            .find(|pending| pending.request == Some(request))
        else {
            return false;
        };
        pending.receipt = Some(if refused {
            Receipt::Refused
        } else {
            Receipt::Completed
        });
        pending.list = None;
        self.wants_list = true;
        true
    }

    /// Check again: every sent deletion wants a new list.
    pub(in crate::view) fn check_again(&mut self) -> bool {
        for pending in &mut self.pending {
            if pending.request.is_some() {
                pending.list = None;
                self.wants_list = true;
            }
        }
        self.wants_list
    }

    /// A list was asked for as `request`, for whatever reason (a deletion,
    /// a lag notice, Check again). It decides each deletion that wanted
    /// one, and takes over from a list it superseded: a list still awaited
    /// when a new one is asked for will not be answered.
    pub(in crate::view) fn list_asked(&mut self, request: RequestId) {
        let wanted = std::mem::take(&mut self.wants_list);
        for pending in &mut self.pending {
            let superseded = pending.list.is_some();
            let waiting = wanted && pending.request.is_some() && pending.list.is_none();
            if superseded || waiting {
                pending.list = Some(request);
            }
        }
    }

    /// Whether a list is wanted that has not been asked for.
    pub(in crate::view) fn wants_list(&self) -> bool {
        self.wants_list
    }

    /// One of the threads is gone; a deletion whose threads are all gone
    /// is over.
    pub(in crate::view) fn deleted(&mut self, thread: &ThreadId) {
        for pending in &mut self.pending {
            pending.threads.remove(thread);
        }
        self.pending.retain(|pending| !pending.threads.is_empty());
    }

    /// The list asked for as `request` arrived, after removing every thread
    /// it no longer has. What it decided, deletion by deletion.
    pub(in crate::view) fn listed(&mut self, request: RequestId) -> Vec<Outcome> {
        let mut outcomes = Vec::new();
        self.pending.retain_mut(|pending| {
            if pending.list != Some(request) {
                return true;
            }
            pending.list = None;
            match pending.receipt {
                Some(Receipt::Refused) => {
                    outcomes.push(Outcome::Stays);
                    false
                }
                _ => {
                    pending.unconfirmed = true;
                    outcomes.push(Outcome::Unconfirmed);
                    true
                }
            }
        });
        outcomes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(ids: &[&str]) -> Vec<ThreadId> {
        ids.iter().map(|id| ThreadId::new(*id)).collect()
    }

    #[test]
    fn a_success_receipt_alone_releases_nothing() {
        let mut deletions = Deletions::default();
        deletions.begin(RequestId(1), ids(&["parent", "child"]));
        assert!(deletions.waiting(RequestId(1)));
        deletions.sent(RequestId(1), RequestId(2));
        assert!(deletions.receipt(RequestId(2), false));
        assert!(deletions.includes(&ThreadId::new("child")), "still closed");
        assert!(deletions.wants_list());
        deletions.list_asked(RequestId(3));
        // A list that still has the thread after success: not decided.
        assert_eq!(deletions.listed(RequestId(3)), vec![Outcome::Unconfirmed]);
        assert!(deletions.unconfirmed(&ThreadId::new("parent")));
        // Its removal, from any source, ends it.
        deletions.deleted(&ThreadId::new("parent"));
        deletions.deleted(&ThreadId::new("child"));
        assert!(!deletions.includes(&ThreadId::new("child")));
    }

    #[test]
    fn a_refusal_releases_only_when_a_later_list_still_has_the_thread() {
        let mut deletions = Deletions::default();
        deletions.begin(RequestId(1), ids(&["one"]));
        deletions.sent(RequestId(1), RequestId(2));
        deletions.list_asked(RequestId(3));
        assert!(deletions.receipt(RequestId(2), true));
        assert!(
            deletions.listed(RequestId(3)).is_empty(),
            "an older list decides nothing"
        );
        assert!(deletions.includes(&ThreadId::new("one")));
        deletions.list_asked(RequestId(4));
        assert_eq!(deletions.listed(RequestId(4)), vec![Outcome::Stays]);
        assert!(!deletions.includes(&ThreadId::new("one")));
    }

    #[test]
    fn a_list_superseded_by_a_lag_notice_passes_its_decision_on() {
        let mut deletions = Deletions::default();
        deletions.begin(RequestId(1), ids(&["one"]));
        deletions.sent(RequestId(1), RequestId(2));
        assert!(deletions.receipt(RequestId(2), true));
        deletions.list_asked(RequestId(3));
        // The lag notice drops list 3 unanswered and asks for list 4.
        deletions.list_asked(RequestId(4));
        assert!(deletions.listed(RequestId(3)).is_empty());
        assert_eq!(deletions.listed(RequestId(4)), vec![Outcome::Stays]);
        assert!(!deletions.includes(&ThreadId::new("one")));
    }

    #[test]
    fn past_the_bound_or_a_stopped_engine_says_unconfirmed() {
        let mut deletions = Deletions::default();
        deletions.begin(RequestId(1), ids(&["one"]));
        assert!(
            !deletions.bound_passed(RequestId(1)),
            "not sent: nothing to confirm"
        );
        deletions.sent(RequestId(1), RequestId(2));
        assert!(deletions.bound_passed(RequestId(1)));
        assert!(deletions.unconfirmed(&ThreadId::new("one")));
        assert!(deletions.check_again());
        deletions.begin(RequestId(5), ids(&["two"]));
        deletions.engine_stopped();
        assert!(
            deletions.includes(&ThreadId::new("two")),
            "held through a stop"
        );
        assert!(deletions.unconfirmed(&ThreadId::new("two")));
        deletions.abandon(RequestId(5));
        assert!(!deletions.includes(&ThreadId::new("two")));
    }
}
