//! What keeping the sidebar's projection cost, for the measure code: full
//! rebuilds, which grow with every listed thread, and patches, which touch
//! one row and its folder.

use std::cell::Cell;

/// Counts since the last [`take`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Counts {
    pub(crate) rebuilds: usize,
    pub(crate) patches: usize,
}

thread_local! {
    static COUNTS: Cell<Counts> = const {
        Cell::new(Counts {
            rebuilds: 0,
            patches: 0,
        })
    };
}

fn count(f: impl FnOnce(&mut Counts)) {
    COUNTS.with(|cell| {
        let mut counts = cell.get();
        f(&mut counts);
        cell.set(counts);
    });
}

pub(super) fn rebuilt() {
    count(|counts| counts.rebuilds += 1);
}

pub(super) fn patched() {
    count(|counts| counts.patches += 1);
}

/// The counts so far, and a fresh start.
#[cfg(any(test, feature = "snapshots"))]
pub(crate) fn take() -> Counts {
    COUNTS.with(|cell| cell.replace(Counts::default()))
}
