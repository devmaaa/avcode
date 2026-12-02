//! What drawing the Recessed Wells cost, for the measure code: the rows
//! placed and built, which grow with the rows in their windows. Records
//! read are counted where they are read
//! ([`crate::thread::delegation::Delegations::records_read`]).

use std::cell::Cell;

/// Counts since the last [`take`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Counts {
    /// Well rows built (projected for drawing).
    pub(crate) rows: usize,
    /// Rows measured for the body's height and window.
    pub(crate) measured: usize,
    /// Wells drawn.
    pub(crate) wells: usize,
}

thread_local! {
    static COUNTS: Cell<Counts> = const {
        Cell::new(Counts {
            rows: 0,
            measured: 0,
            wells: 0,
        })
    };
}

pub(in crate::conversation::delegation) fn well(rows: usize, measured: usize) {
    COUNTS.with(|cell| {
        let mut counts = cell.get();
        counts.rows += rows;
        counts.measured += measured;
        counts.wells += 1;
        cell.set(counts);
    });
}

/// The counts so far, and a fresh start.
#[cfg(feature = "snapshots")]
pub(crate) fn take() -> Counts {
    COUNTS.with(|cell| cell.replace(Counts::default()))
}
