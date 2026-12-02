//! Every thread's summary, by id, behind access that counts each summary it
//! hands out: one for a lookup by id, one per summary for a walk. A drawing
//! path that walks every thread in place of an index shows in the count
//! ([`Summaries::reads`]), so a check with unrelated threads present fails.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;

use avcode_events::{ThreadId, ThreadSummary};

#[derive(Debug, Default)]
pub(crate) struct Summaries {
    map: BTreeMap<ThreadId, Rc<ThreadSummary>>,
    read: Cell<usize>,
}

impl Summaries {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    fn count(&self, read: usize) {
        self.read.set(self.read.get() + read);
    }

    pub(crate) fn get(&self, id: &ThreadId) -> Option<&Rc<ThreadSummary>> {
        self.count(1);
        self.map.get(id)
    }

    pub(crate) fn contains_key(&self, id: &ThreadId) -> bool {
        self.count(1);
        self.map.contains_key(id)
    }

    /// Every summary in id order, each one counted as it is handed out.
    pub(crate) fn values(&self) -> impl Iterator<Item = &Rc<ThreadSummary>> {
        self.map.values().inspect(|_| self.count(1))
    }

    /// Every entry in id order, each one counted as it is handed out.
    #[cfg(test)]
    pub(crate) fn iter(&self) -> impl Iterator<Item = (&ThreadId, &Rc<ThreadSummary>)> {
        self.map.iter().inspect(|_| self.count(1))
    }

    pub(crate) fn insert(
        &mut self,
        id: ThreadId,
        summary: Rc<ThreadSummary>,
    ) -> Option<Rc<ThreadSummary>> {
        self.map.insert(id, summary)
    }

    pub(crate) fn remove(&mut self, id: &ThreadId) -> Option<Rc<ThreadSummary>> {
        self.map.remove(id)
    }

    pub(crate) fn clear(&mut self) {
        self.map.clear();
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    /// Summaries handed out since start.
    #[cfg(any(test, feature = "snapshots"))]
    pub(crate) fn reads(&self) -> usize {
        self.read.get()
    }
}

impl FromIterator<(ThreadId, Rc<ThreadSummary>)> for Summaries {
    fn from_iter<I: IntoIterator<Item = (ThreadId, Rc<ThreadSummary>)>>(entries: I) -> Self {
        Self {
            map: entries.into_iter().collect(),
            read: Cell::new(0),
        }
    }
}

impl Extend<(ThreadId, Rc<ThreadSummary>)> for Summaries {
    fn extend<I: IntoIterator<Item = (ThreadId, Rc<ThreadSummary>)>>(&mut self, entries: I) {
        self.map.extend(entries);
    }
}

#[cfg(test)]
mod tests {
    use avcode_events::{DriverSpec, ThreadInfo};

    use super::*;

    #[test]
    fn a_lookup_counts_one_and_a_walk_counts_every_summary() {
        let summaries: Summaries = (0..50)
            .map(|index| {
                let id = ThreadId::new(format!("t{index}"));
                let summary = ThreadSummary::new(
                    ThreadInfo {
                        id: id.clone(),
                        parent: None,
                        driver: DriverSpec::Codex,
                    },
                    "T".into(),
                    0,
                );
                (id, Rc::new(summary))
            })
            .collect();
        assert!(summaries.get(&ThreadId::new("t7")).is_some());
        assert_eq!(summaries.reads(), 1);
        assert_eq!(summaries.values().count(), 50);
        assert_eq!(summaries.reads(), 51);
        let found = summaries.iter().find(|(id, _)| id.0 == "t3").is_some();
        assert!(found && summaries.reads() > 51);
    }
}
