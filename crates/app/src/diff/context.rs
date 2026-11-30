//! Indexes unchanged stretches omitted from a bounded preview.

use super::patch::{self, Position};
use super::preview::write_preview_line;
use super::{Kind, Line};

const PAGE_LINES: usize = 16;

pub(crate) struct Gap {
    count: usize,
    start: Position,
    offsets: Vec<usize>,
}

impl Gap {
    fn new(rows: &[Line<'_>], start: Position) -> Self {
        let mut offset = start.old_bytes;
        let mut offsets = vec![offset];
        for page in rows.chunks(PAGE_LINES) {
            offset += page.iter().map(|row| row.text.len()).sum::<usize>();
            offsets.push(offset);
        }
        Self {
            count: rows.len(),
            start,
            offsets,
        }
    }

    pub(crate) fn pages(&self) -> usize {
        self.offsets.len() - 1
    }

    pub(crate) fn page(&self, before: &str, index: usize) -> Option<(String, usize, String)> {
        let start_byte = *self.offsets.get(index)?;
        let end_byte = *self.offsets.get(index + 1)?;
        let skipped = index * PAGE_LINES;
        let count = (self.count - skipped).min(PAGE_LINES);
        let start = Position {
            old: self.start.old + skipped,
            new: self.start.new + skipped,
            old_bytes: start_byte,
        };
        let end = Position {
            old: start.old + count,
            new: start.new + count,
            old_bytes: end_byte,
        };
        let mut patch = patch::file_header("context", false, true);
        patch::write_range(&mut patch, start, end);
        for text in before.get(start_byte..end_byte)?.split_inclusive('\n') {
            write_preview_line(&mut patch, Line::new(Kind::Context, text));
        }
        let label = format!("Unchanged lines {}–{}", start.old + 1, end.old);
        Some((patch, count, label))
    }
}

pub(super) fn collect(gaps: &mut Vec<Gap>, rows: &[Line<'_>], mut start: Position) {
    for run in rows.chunk_by(|a, b| (a.kind == Kind::Context) == (b.kind == Kind::Context)) {
        if run.first().is_some_and(|row| row.kind == Kind::Context) {
            gaps.push(Gap::new(run, start));
        }
        start.advance(run);
    }
}
