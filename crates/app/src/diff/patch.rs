//! Unified patch formatting, independent of the bounded card preview.

use std::fmt::Write as _;
use std::ops::Range;

use super::{Kind, Line};

const CONTEXT: usize = 3;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Position {
    pub(super) old: usize,
    pub(super) new: usize,
    pub(super) old_bytes: usize,
}

impl Position {
    pub(super) fn advance(&mut self, rows: &[Line<'_>]) {
        for line in rows {
            self.old += usize::from(line.kind != Kind::Add);
            self.new += usize::from(line.kind != Kind::Remove);
            if line.kind != Kind::Add {
                self.old_bytes += line.text.len();
            }
        }
    }
}

pub(super) fn regions(rows: &[Line<'_>], context: usize) -> Vec<Range<usize>> {
    let mut regions: Vec<Range<usize>> = Vec::new();
    for (index, _) in rows
        .iter()
        .enumerate()
        .filter(|(_, line)| line.kind != Kind::Context)
    {
        let start = index.saturating_sub(context);
        let end = (index + context + 1).min(rows.len());
        match regions.last_mut() {
            Some(last) if start <= last.end => last.end = end,
            _ => regions.push(start..end),
        }
    }
    regions
}

pub(super) fn from_alignment(path: &str, created: bool, rows: &[Line<'_>]) -> String {
    let mut patch = file_header(path, created, !rows.is_empty());
    let mut start = Position::default();
    let mut next = 0;
    for region in regions(rows, CONTEXT) {
        start.advance(&rows[next..region.start]);
        let mut end = start;
        end.advance(&rows[region.clone()]);
        write_range(&mut patch, start, end);
        for line in &rows[region.clone()] {
            write_line(&mut patch, line.kind.marker(), line.text);
        }
        next = region.end;
        start = end;
    }
    patch
}

pub(super) fn file_header(path: &str, created: bool, has_rows: bool) -> String {
    let old = header_path('a', path);
    let new = header_path('b', path);
    let mut patch = format!("diff --git {old} {new}\n");
    if created {
        patch.push_str("new file mode 100644\n");
    }
    // Git represents empty creation with its extended header alone.
    if has_rows {
        let original = if created { "/dev/null" } else { &old };
        let _ = writeln!(patch, "--- {original}\n+++ {new}");
    }
    patch
}

fn header_path(side: char, path: &str) -> String {
    if path
        .bytes()
        .all(|b| b.is_ascii_graphic() && !matches!(b, b'"' | b'\\'))
    {
        return format!("{side}/{path}");
    }
    let mut quoted = format!("\"{side}/");
    for byte in path.bytes() {
        match byte {
            b'"' | b'\\' => {
                quoted.push('\\');
                quoted.push(char::from(byte));
            }
            b' '..=b'~' => quoted.push(char::from(byte)),
            _ => {
                let _ = write!(quoted, "\\{byte:03o}");
            }
        }
    }
    quoted.push('"');
    quoted
}

pub(super) fn write_range(patch: &mut String, start: Position, end: Position) {
    let old_count = end.old - start.old;
    let new_count = end.new - start.new;
    let old_start = start.old + usize::from(old_count != 0);
    let new_start = start.new + usize::from(new_count != 0);
    let _ = writeln!(
        patch,
        "@@ -{old_start},{old_count} +{new_start},{new_count} @@"
    );
}

pub(super) fn write_line(patch: &mut String, marker: char, text: &str) {
    patch.push(marker);
    patch.push_str(text);
    if !text.ends_with('\n') {
        patch.push_str("\n\\ No newline at end of file\n");
    }
}
