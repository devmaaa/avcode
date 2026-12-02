//! Marks the work a copy does on its background task, so the off-screen
//! checks can tell that writing the Markdown never moved onto the window
//! thread.

#[cfg(feature = "snapshots")]
use std::cell::Cell;
#[cfg(feature = "snapshots")]
use std::sync::atomic::{AtomicUsize, Ordering};

#[cfg(feature = "snapshots")]
thread_local! {
    static ON_WORKER: Cell<bool> = const { Cell::new(false) };
}

/// Copies written on the background task, and anywhere else.
#[cfg(feature = "snapshots")]
static WRITTEN: [AtomicUsize; 2] = [AtomicUsize::new(0), AtomicUsize::new(0)];

/// Runs `work` as the copy's background task.
pub(super) fn run<T>(work: impl FnOnce() -> T) -> T {
    #[cfg(feature = "snapshots")]
    ON_WORKER.set(true);
    let result = work();
    #[cfg(feature = "snapshots")]
    ON_WORKER.set(false);
    result
}

/// Counts one Markdown copy, by where it was written.
pub(super) fn note_markdown() {
    #[cfg(feature = "snapshots")]
    WRITTEN[usize::from(!ON_WORKER.get())].fetch_add(1, Ordering::Relaxed);
}

/// How many copies were written on the background task and elsewhere.
#[cfg(feature = "snapshots")]
pub(crate) fn written() -> (usize, usize) {
    (
        WRITTEN[0].load(Ordering::Relaxed),
        WRITTEN[1].load(Ordering::Relaxed),
    )
}
