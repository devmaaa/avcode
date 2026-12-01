//! Limits the rows and per-line text offered to the diff component.

use std::ops::Range;
use std::path::Path;

use super::context::{self, Gap};
use super::patch::{self, Position};
use super::{Kind, Line, align};

const MAX_ROWS: usize = 768;
const MAX_LINE_BYTES: usize = 2048;
const PREVIEW_CONTEXT: usize = 12;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Contents {
    Created,
    CreatedEmpty,
    Unchanged,
    Emptied,
    Changed,
}

impl Contents {
    pub(crate) fn label(&self) -> Option<&'static str> {
        match self {
            Self::Created => Some("Created file"),
            Self::CreatedEmpty => Some("Created empty file"),
            Self::Unchanged => Some("No changes"),
            Self::Emptied => Some("All text removed"),
            Self::Changed => None,
        }
    }
}

pub(crate) struct Preview {
    pub(crate) patch: String,
    pub(crate) display_patch: String,
    pub(crate) contents: Contents,
    pub(crate) rows: usize,
    pub(crate) added: usize,
    pub(crate) removed: usize,
    pub(crate) total_rows: usize,
    pub(crate) omitted_changes: bool,
    pub(crate) clipped_lines: bool,
    pub(crate) exact: bool,
    pub(crate) endings: Option<String>,
    pub(crate) special_text: Option<&'static str>,
    pub(crate) gaps: Vec<Gap>,
}

pub(crate) fn prepare(path: &str, before: Option<&str>, after: &str) -> Preview {
    if before == Some(after) {
        return empty(Contents::Unchanged, String::new());
    }
    let created = before.is_none();
    if created && after.is_empty() {
        return empty(
            Contents::CreatedEmpty,
            patch::file_header(path, true, false),
        );
    }

    let alignment = align(before.unwrap_or_default(), after);
    let rows = &alignment.rows;
    let contents = if after.is_empty() {
        Contents::Emptied
    } else if created {
        Contents::Created
    } else {
        Contents::Changed
    };
    let display = display(path, rows, created);
    let stats = Stats::new(rows);
    Preview {
        patch: patch::from_alignment(path, created, rows),
        display_patch: display.patch,
        contents,
        rows: display.rows,
        added: stats.added,
        removed: stats.removed,
        total_rows: rows.len(),
        omitted_changes: display.changes < stats.added + stats.removed,
        clipped_lines: display.clipped_lines,
        exact: alignment.exact,
        endings: stats.endings(),
        special_text: stats.special_text(),
        gaps: display.gaps,
    }
}

pub(crate) fn supplied(path: &str, patch: &str) -> Preview {
    let display_patch = if patch.trim_start().starts_with("@@ ") {
        format!(
            "{}{patch}",
            patch::file_header(&preview_filename(path), false, true)
        )
    } else {
        patch.to_owned()
    };
    let (mut count, mut added, mut removed) = (0, 0, 0);
    let mut in_hunk = false;
    for line in patch.lines() {
        if line.starts_with("@@ ") {
            in_hunk = true;
            count += 1;
        } else if line.starts_with("diff --git ") {
            in_hunk = false;
        } else if in_hunk && line.starts_with(['+', '-', ' ', '\\']) {
            count += 1;
            added += usize::from(line.starts_with('+'));
            removed += usize::from(line.starts_with('-'));
        }
    }
    Preview {
        patch: patch.to_owned(),
        display_patch,
        contents: Contents::Changed,
        rows: count,
        added,
        removed,
        total_rows: count,
        omitted_changes: false,
        clipped_lines: false,
        exact: true,
        endings: None,
        special_text: None,
        gaps: Vec::new(),
    }
}

fn empty(contents: Contents, patch: String) -> Preview {
    Preview {
        patch,
        display_patch: String::new(),
        contents,
        rows: 0,
        total_rows: 0,
        omitted_changes: false,
        added: 0,
        removed: 0,
        clipped_lines: false,
        exact: true,
        endings: None,
        special_text: None,
        gaps: Vec::new(),
    }
}

struct Display {
    patch: String,
    rows: usize,
    changes: usize,
    clipped_lines: bool,
    gaps: Vec<Gap>,
}

fn sections(rows: &[Line<'_>]) -> Vec<Range<usize>> {
    if rows.len() <= MAX_ROWS {
        std::iter::once(0..rows.len()).collect()
    } else {
        let sections = patch::regions(rows, PREVIEW_CONTEXT);
        if sections.iter().map(Range::len).sum::<usize>() <= MAX_ROWS {
            return sections;
        }
        // A dense rewrite can easily exhaust the row budget on removals.
        // Show both ends of the replacement.
        let first = sections.first().map_or(0, |section| section.start);
        let last = sections.last().map_or(0, |section| section.end);
        vec![first..first + MAX_ROWS / 2, last - MAX_ROWS / 2..last]
    }
}

fn display(path: &str, rows: &[Line<'_>], created: bool) -> Display {
    let mut output = Display {
        patch: patch::file_header(&preview_filename(path), created, true),
        rows: 0,
        changes: 0,
        clipped_lines: false,
        gaps: Vec::new(),
    };
    let (mut position, mut next) = (Position::default(), 0);
    for Range { start, end } in sections(rows) {
        context::collect(&mut output.gaps, &rows[next..start], position);
        position.advance(&rows[next..start]);
        let shown = &rows[start..end];
        let mut finish = position;
        finish.advance(shown);
        patch::write_range(&mut output.patch, position, finish);
        for line in shown {
            output.clipped_lines |= write_preview_line(&mut output.patch, *line);
            output.changes += usize::from(line.kind != Kind::Context);
        }
        output.rows += shown.len();
        next = end;
        position = finish;
    }
    context::collect(&mut output.gaps, &rows[next..], position);
    output
}

fn preview_filename(path: &str) -> String {
    let extension = Path::new(path).extension().and_then(|part| part.to_str());
    match extension {
        Some(extension)
            if extension.len() <= 24 && extension.bytes().all(|b| b.is_ascii_alphanumeric()) =>
        {
            format!("preview.{extension}")
        }
        _ => "preview".into(),
    }
}

pub(super) fn write_preview_line(patch: &mut String, line: Line<'_>) -> bool {
    let (content, ending) = split_ending(line.text);
    if content.len() <= MAX_LINE_BYTES {
        patch::write_line(patch, line.kind.marker(), line.text);
        return false;
    }
    patch.push(line.kind.marker());
    patch.push_str(&content[..content.floor_char_boundary(MAX_LINE_BYTES)]);
    patch.push('…');
    if ending.is_empty() {
        patch.push_str("\n\\ No newline at end of file\n");
    } else {
        patch.push_str(ending);
    }
    true
}

fn split_ending(text: &str) -> (&str, &str) {
    if let Some(text) = text.strip_suffix("\r\n") {
        (text, "\r\n")
    } else if let Some(text) = text.strip_suffix('\n') {
        (text, "\n")
    } else {
        (text, "")
    }
}

#[derive(Default)]
struct Stats {
    added: usize,
    removed: usize,
    before: u8,
    after: u8,
    bom: bool,
    lone_cr: bool,
}

impl Stats {
    fn new(rows: &[Line<'_>]) -> Self {
        let mut stats = Self::default();
        for row in rows.iter().filter(|row| row.kind != Kind::Context) {
            let (content, ending) = split_ending(row.text);
            let flag = match ending {
                "\r\n" => 1,
                "\n" => 2,
                _ => 4,
            };
            if row.kind == Kind::Add {
                stats.added += 1;
                stats.after |= flag;
            } else {
                stats.removed += 1;
                stats.before |= flag;
            }
            stats.bom |= content.contains('\u{feff}');
            stats.lone_cr |= content.contains('\r');
        }
        stats
    }

    fn endings(&self) -> Option<String> {
        (self.before != 0 && self.after != 0 && self.before != self.after).then(|| {
            format!(
                "Line endings · {} → {}",
                ending_names(self.before),
                ending_names(self.after),
            )
        })
    }

    fn special_text(&self) -> Option<&'static str> {
        match (self.bom, self.lone_cr) {
            (true, true) => {
                Some("Changed lines contain a byte order mark and a lone carriage return")
            }
            (true, false) => Some("Changed lines contain a byte order mark"),
            (false, true) => Some("Changed lines contain a lone carriage return"),
            (false, false) => None,
        }
    }
}

fn ending_names(flags: u8) -> String {
    [(1, "CRLF"), (2, "LF"), (4, "no final newline")]
        .into_iter()
        .filter(|(flag, _)| flags & flag != 0)
        .map(|(_, name)| name)
        .collect::<Vec<_>>()
        .join(", ")
}
