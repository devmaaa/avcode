//! How many threads are at work under each thread, itself included, kept
//! one summary at a time: "Stop N threads" reads one number instead of
//! visiting every thread. A change walks only the changed thread's line of
//! parents ([`Working::steps`] counts the walk).

use std::collections::{HashMap, HashSet};

use avcode_events::{ThreadActivity, ThreadId, ThreadSummary};

use super::Summaries;

/// A tree deeper than this is malformed; the walk stops there.
const DEEPEST: usize = 64;

#[derive(Debug, Default)]
pub(crate) struct Working {
    under: HashMap<ThreadId, usize>,
    steps: usize,
}

/// Whether `thread` is at work: its turn runs, stalls or waits for the
/// person.
pub(crate) fn at_work(thread: &ThreadSummary) -> bool {
    matches!(
        thread.activity,
        ThreadActivity::Running
            | ThreadActivity::Stalled
            | ThreadActivity::WaitingForPermission
            | ThreadActivity::WaitingForQuestion
    )
}

impl Working {
    /// Threads at work under `id`, itself included.
    pub(crate) fn under(&self, id: &ThreadId) -> usize {
        self.under.get(id).copied().unwrap_or(0)
    }

    /// Parent steps walked by updates since start, for the checks.
    #[cfg(any(test, feature = "snapshots"))]
    pub(crate) fn steps(&self) -> usize {
        self.steps
    }

    /// Takes a new or changed summary; `summaries` holds the others.
    pub(crate) fn observe(
        &mut self,
        previous: Option<&ThreadSummary>,
        next: &ThreadSummary,
        summaries: &Summaries,
    ) {
        let id = &next.info.id;
        let was = previous.is_some_and(at_work);
        let parent_moved =
            previous.is_some_and(|previous| previous.info.parent != next.info.parent);
        if parent_moved {
            let subtree = self.under(id);
            if let Some(previous) = previous {
                self.add(
                    previous.info.parent.as_ref(),
                    summaries,
                    -(subtree as isize),
                );
            }
            self.add(next.info.parent.as_ref(), summaries, subtree as isize);
        }
        let now = at_work(next);
        if was != now {
            let change = if now { 1 } else { -1 };
            self.bump(id, change);
            self.add(next.info.parent.as_ref(), summaries, change);
        }
    }

    /// Drops a deleted thread and what it carried from its parents.
    pub(crate) fn forget(&mut self, previous: &ThreadSummary, summaries: &Summaries) {
        let subtree = self.under.remove(&previous.info.id).unwrap_or(0);
        self.add(
            previous.info.parent.as_ref(),
            summaries,
            -(subtree as isize),
        );
    }

    pub(crate) fn clear(&mut self) {
        self.under.clear();
    }

    /// Adds `change` to `from` and each of its parents.
    fn add(&mut self, from: Option<&ThreadId>, summaries: &Summaries, change: isize) {
        if change == 0 {
            return;
        }
        let mut seen = HashSet::new();
        let mut current = from.cloned();
        while let Some(id) = current {
            self.steps += 1;
            if !seen.insert(id.clone()) || seen.len() > DEEPEST {
                break;
            }
            self.bump(&id, change);
            current = summaries
                .get(&id)
                .and_then(|thread| thread.info.parent.clone());
        }
    }

    fn bump(&mut self, id: &ThreadId, change: isize) {
        let count = self.under.entry(id.clone()).or_default();
        *count = count.saturating_add_signed(change);
        if *count == 0 {
            self.under.remove(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use avcode_events::{DriverSpec, ThreadInfo};

    use super::*;

    fn thread(id: &str, parent: Option<&str>, activity: ThreadActivity) -> ThreadSummary {
        let mut thread = ThreadSummary::new(
            ThreadInfo {
                id: ThreadId::new(id),
                parent: parent.map(ThreadId::new),
                driver: DriverSpec::Codex,
            },
            id.into(),
            0,
        );
        thread.activity = activity;
        thread
    }

    /// Applies `next` as the shell does: observe, then keep it.
    fn apply(working: &mut Working, summaries: &mut Summaries, next: ThreadSummary) {
        let previous = summaries.get(&next.info.id).cloned();
        working.observe(previous.as_deref(), &next, summaries);
        summaries.insert(next.info.id.clone(), Rc::new(next));
    }

    /// The count the old scan gave: every thread at work whose line of
    /// parents reaches `root`, `root` included.
    fn scanned(summaries: &Summaries, root: &str) -> usize {
        summaries
            .values()
            .filter(|thread| {
                if !at_work(thread) {
                    return false;
                }
                let mut current = Some(thread.info.id.clone());
                let mut steps = 0;
                while let Some(id) = current {
                    if id.0 == root {
                        return true;
                    }
                    steps += 1;
                    if steps > DEEPEST {
                        return false;
                    }
                    current = summaries.get(&id).and_then(|row| row.info.parent.clone());
                }
                false
            })
            .count()
    }

    #[test]
    fn the_kept_counts_equal_a_scan_through_every_change() {
        use ThreadActivity::{Idle, Running, WaitingForPermission};
        let mut working = Working::default();
        let mut summaries = Summaries::new();
        let changes = [
            thread("p", None, Running),
            thread("a", Some("p"), Running),
            thread("b", Some("p"), WaitingForPermission),
            thread("aa", Some("a"), Running),
            thread("other", None, Running),
            thread("a", Some("p"), Idle),
            thread("aa", Some("other"), Running),
            thread("p", None, Idle),
            thread("b", Some("p"), Idle),
        ];
        for next in changes {
            apply(&mut working, &mut summaries, next);
            for root in ["p", "a", "b", "aa", "other"] {
                assert_eq!(
                    working.under(&ThreadId::new(root)),
                    scanned(&summaries, root),
                    "{root}"
                );
            }
        }
        let gone = summaries.remove(&ThreadId::new("aa"));
        if let Some(gone) = gone {
            working.forget(&gone, &summaries);
        }
        assert_eq!(working.under(&ThreadId::new("other")), 1);
    }

    #[test]
    fn a_change_walks_its_own_line_not_every_thread() {
        let mut working = Working::default();
        let mut summaries = Summaries::new();
        for index in 0..1_000 {
            apply(
                &mut working,
                &mut summaries,
                thread(&format!("t{index}"), None, ThreadActivity::Idle),
            );
        }
        apply(
            &mut working,
            &mut summaries,
            thread("p", None, ThreadActivity::Idle),
        );
        let before = working.steps();
        apply(
            &mut working,
            &mut summaries,
            thread("c", Some("p"), ThreadActivity::Running),
        );
        assert!(
            working.steps() - before <= 2,
            "{}",
            working.steps() - before
        );
        assert_eq!(working.under(&ThreadId::new("p")), 1);
    }
}
