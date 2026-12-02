//! Deletions confirmed and not yet answered. From confirmation until the
//! engine's answer, every thread in the subtree is being deleted: its
//! composer is closed and says so, so nothing can be typed into a draft
//! the deletion would erase. A refused, failed or abandoned deletion gives
//! the composers back with their text as it was.

use std::collections::{HashMap, HashSet};

use avcode_events::{RequestId, ThreadId};
use gpui_kit::SharedString;

#[derive(Default)]
pub(in crate::view) struct Deletions {
    pending: Vec<Pending>,
}

struct Pending {
    /// Names this deletion while its drafts are being saved.
    wait: RequestId,
    /// The engine's request, once sent.
    request: Option<RequestId>,
    threads: HashSet<ThreadId>,
    /// Each thread's draft at confirmation.
    drafts: HashMap<ThreadId, SharedString>,
}

impl Deletions {
    pub(in crate::view) fn begin(
        &mut self,
        wait: RequestId,
        threads: impl IntoIterator<Item = (ThreadId, SharedString)>,
    ) {
        let drafts: HashMap<_, _> = threads.into_iter().collect();
        self.pending.push(Pending {
            wait,
            request: None,
            threads: drafts.keys().cloned().collect(),
            drafts,
        });
    }

    /// The thread is being deleted: its composer is closed.
    pub(in crate::view) fn includes(&self, thread: &ThreadId) -> bool {
        self.pending
            .iter()
            .any(|pending| pending.threads.contains(thread))
    }

    /// Still waiting for its drafts to be saved, not yet sent.
    pub(in crate::view) fn waiting(&self, wait: RequestId) -> bool {
        self.pending
            .iter()
            .any(|pending| pending.wait == wait && pending.request.is_none())
    }

    pub(in crate::view) fn sent(&mut self, wait: RequestId, request: RequestId) {
        if let Some(pending) = self.pending.iter_mut().find(|pending| pending.wait == wait) {
            pending.request = Some(request);
        }
    }

    /// Not sent after all: the composers are given back.
    pub(in crate::view) fn abandon(&mut self, wait: RequestId) {
        self.pending.retain(|pending| pending.wait != wait);
    }

    /// The engine answered the request; whether it was a deletion.
    pub(in crate::view) fn answered(&mut self, request: RequestId) -> bool {
        let before = self.pending.len();
        self.pending
            .retain(|pending| pending.request != Some(request));
        self.pending.len() != before
    }

    /// The draft a thread had when its deletion was confirmed.
    pub(in crate::view) fn draft_at_confirmation(&self, thread: &ThreadId) -> Option<&str> {
        self.pending
            .iter()
            .find_map(|pending| pending.drafts.get(thread))
            .map(AsRef::as_ref)
    }

    /// One of the threads is gone; a deletion whose threads are all gone
    /// is over even before its answer.
    pub(in crate::view) fn deleted(&mut self, thread: &ThreadId) {
        for pending in &mut self.pending {
            pending.threads.remove(thread);
        }
        self.pending.retain(|pending| !pending.threads.is_empty());
    }

    /// The engine stopped: nothing will answer.
    pub(in crate::view) fn clear(&mut self) {
        self.pending.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn threads(ids: &[&str]) -> Vec<(ThreadId, SharedString)> {
        ids.iter()
            .map(|id| {
                (
                    ThreadId::new(*id),
                    SharedString::from(format!("draft {id}")),
                )
            })
            .collect()
    }

    #[test]
    fn a_subtree_is_closed_from_confirmation_until_the_answer() {
        let mut deletions = Deletions::default();
        deletions.begin(RequestId(1), threads(&["parent", "child"]));
        assert!(deletions.includes(&ThreadId::new("child")));
        assert!(deletions.waiting(RequestId(1)));
        deletions.sent(RequestId(1), RequestId(2));
        assert!(!deletions.waiting(RequestId(1)), "sent, it no longer waits");
        assert!(deletions.includes(&ThreadId::new("parent")), "still closed");
        assert_eq!(
            deletions.draft_at_confirmation(&ThreadId::new("child")),
            Some("draft child")
        );
        assert!(!deletions.answered(RequestId(9)));
        assert!(deletions.answered(RequestId(2)));
        assert!(!deletions.includes(&ThreadId::new("parent")));
    }

    #[test]
    fn an_abandoned_or_finished_deletion_gives_the_threads_back() {
        let mut deletions = Deletions::default();
        deletions.begin(RequestId(1), threads(&["one"]));
        deletions.begin(RequestId(3), threads(&["two", "three"]));
        deletions.abandon(RequestId(1));
        assert!(!deletions.includes(&ThreadId::new("one")));
        deletions.deleted(&ThreadId::new("two"));
        assert!(deletions.includes(&ThreadId::new("three")));
        deletions.deleted(&ThreadId::new("three"));
        assert!(!deletions.waiting(RequestId(3)), "all gone, it is over");
        deletions.begin(RequestId(5), threads(&["four"]));
        deletions.clear();
        assert!(!deletions.includes(&ThreadId::new("four")));
    }
}
