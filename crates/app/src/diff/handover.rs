//! Hands a diff's source to the preparing worker a bounded step at a time.
//!
//! The source lives in the thread's copy on the window thread, which the
//! worker cannot borrow. Copying it whole when a card first draws would do
//! work proportional to the diff in one frame; this copies at most
//! [`STEP_BYTES`] per frame, and the worker starts once all of it is there.

use avcode_events::Diff as Change;

/// Bytes copied in one frame.
pub(crate) const STEP_BYTES: usize = 256 * 1024;

/// Steps taken and the most bytes one step copied, for the off-screen
/// checks.
#[cfg(feature = "snapshots")]
static STEPS: [std::sync::atomic::AtomicUsize; 2] = [
    std::sync::atomic::AtomicUsize::new(0),
    std::sync::atomic::AtomicUsize::new(0),
];

#[cfg(feature = "snapshots")]
pub(crate) fn snapshot_steps() -> (usize, usize) {
    use std::sync::atomic::Ordering;
    (
        STEPS[0].load(Ordering::Relaxed),
        STEPS[1].load(Ordering::Relaxed),
    )
}

/// A copy of a diff's source being made. The card that holds it is kept by
/// the source's revision, so every step reads the same text.
#[derive(Debug)]
pub(crate) struct Handover {
    /// Taken when complete.
    copy: Option<Change>,
    /// Bytes copied so far of each field, in [`fields`] order.
    done: [usize; 4],
    /// Bytes copied in all, for the tests that keep each step bounded.
    #[cfg(test)]
    pub(crate) copied: Vec<usize>,
}

fn fields(change: &Change) -> [&str; 4] {
    [
        &change.path,
        change.old_text.as_deref().unwrap_or_default(),
        &change.new_text,
        change.unified_patch.as_deref().unwrap_or_default(),
    ]
}

impl Handover {
    /// Begins a copy of `source`. Nothing of its text is copied yet.
    pub(crate) fn new(source: &Change) -> Self {
        Self {
            copy: Some(Change {
                operation: source.operation.clone(),
                unified_patch: source.unified_patch.as_ref().map(|_| String::new()),
                path: String::new(),
                old_text: source.old_text.as_ref().map(|_| String::new()),
                new_text: String::new(),
            }),
            done: [0; 4],
            #[cfg(test)]
            copied: Vec::new(),
        }
    }

    /// Copies up to [`STEP_BYTES`] more of `source`, and gives the whole
    /// copy once nothing is left.
    pub(crate) fn step(&mut self, source: &Change) -> Option<Change> {
        let mut budget = STEP_BYTES;
        let sources = fields(source);
        for (field, text) in sources.iter().enumerate() {
            let from = self.done[field];
            if from >= text.len() || budget == 0 {
                continue;
            }
            let to = text.floor_char_boundary((from + budget).min(text.len()));
            // A single character never exceeds the budget's room for long.
            let to = if to == from {
                text.ceil_char_boundary(from + 1)
            } else {
                to
            };
            if let Some(copy) = &mut self.copy {
                target(copy, field).push_str(&text[from..to]);
            }
            self.done[field] = to;
            budget = budget.saturating_sub(to - from);
        }
        #[cfg(test)]
        self.copied.push(STEP_BYTES - budget);
        #[cfg(feature = "snapshots")]
        {
            use std::sync::atomic::Ordering;
            STEPS[0].fetch_add(1, Ordering::Relaxed);
            STEPS[1].fetch_max(STEP_BYTES - budget, Ordering::Relaxed);
        }
        let complete = sources
            .iter()
            .zip(self.done)
            .all(|(text, done)| done >= text.len());
        if complete { self.copy.take() } else { None }
    }
}

fn target(copy: &mut Change, field: usize) -> &mut String {
    match field {
        0 => &mut copy.path,
        1 => copy.old_text.get_or_insert_with(String::new),
        2 => &mut copy.new_text,
        _ => copy.unified_patch.get_or_insert_with(String::new),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_step_copies_a_bounded_amount_and_the_whole_source_arrives() {
        let source = Change {
            operation: None,
            unified_patch: None,
            path: "large.txt".into(),
            old_text: Some("界".repeat(400_000)),
            new_text: "new line\n".repeat(100_000),
        };
        let mut handover = Handover::new(&source);
        assert!(handover.copied.is_empty());
        let mut steps = 0;
        let copy = loop {
            steps += 1;
            if let Some(copy) = handover.step(&source) {
                break copy;
            }
        };
        assert_eq!(copy, source);
        let total = source.path.len()
            + source.old_text.as_ref().map_or(0, String::len)
            + source.new_text.len();
        assert_eq!(handover.copied.iter().sum::<usize>(), total);
        assert!(handover.copied.iter().all(|&bytes| bytes <= STEP_BYTES));
        assert_eq!(steps, total.div_ceil(STEP_BYTES));
    }

    #[test]
    fn a_small_source_arrives_in_one_step() {
        let source = Change {
            operation: None,
            unified_patch: Some("@@ -1 +1 @@\n-a\n+b\n".into()),
            path: "a.txt".into(),
            old_text: None,
            new_text: String::new(),
        };
        assert_eq!(Handover::new(&source).step(&source), Some(source));
    }
}
