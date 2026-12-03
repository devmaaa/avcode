//! A pure plan over source ranges and fixed cell widths.

mod unicode;
#[cfg(any(test, feature = "snapshots"))]
pub(crate) use unicode::{DISTINCT_BY_EYE, target};
pub(crate) use unicode::{Notes, Spell, ambiguous, every_marked};

/// Whether a drawable cluster carries marks over or under its base, whose
/// height decides how small the letter has to be drawn.
pub(crate) fn has_marks(cluster: &str) -> bool {
    cluster.chars().skip(1).any(unicode::mark)
}

use std::{borrow::Cow, ops::Range};
use unicode_segmentation::UnicodeSegmentation as _;
use unicode_width::UnicodeWidthStr as _;

/// The longest escape is ⟨U+10FFFF⟩.
pub(crate) const MAX_CELLS: usize = 10;
const LINE_BREAK: &str = "⟨LF⟩";
/// How an empty value is spelled, so it never draws like a blank one.
const EMPTY: &str = "⟨empty⟩";
const LINE_BREAK_CELLS: usize = 4;
// A single grapheme can have arbitrarily many overlaid marks. Expose the
// scalars if the cluster would make a terminal-style line unreadable.
const MAX_CLUSTER_BYTES: usize = 96;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Text,
    OrphanMark,
    Escape,
    LineBreak,
}

#[derive(Clone, Copy)]
struct Unit {
    end: u32,
    cells: u8,
    kind: Kind,
}

#[derive(Debug)]
pub(crate) struct Row {
    /// Includes the original newline if this row ends a source line.
    pub(crate) source: Range<usize>,
    pub(crate) cells: usize,
    units: Range<usize>,
}

pub(crate) struct Piece<'a> {
    pub(crate) start: usize,
    pub(crate) text: &'a str,
    pub(crate) cells: usize,
    pub(crate) kind: Kind,
}

impl Piece<'_> {
    pub(crate) fn display(&self) -> Cow<'_, str> {
        match self.kind {
            Kind::LineBreak => Cow::Borrowed(LINE_BREAK),
            Kind::Escape if self.text == "\t" => Cow::Borrowed("⟨TAB⟩"),
            Kind::Escape => self.text.chars().next().map_or(Cow::Borrowed(""), |c| {
                Cow::Owned(format!("⟨U+{:04X}⟩", u32::from(c)))
            }),
            Kind::OrphanMark => Cow::Owned(format!("◌{}", self.text)),
            _ => Cow::Borrowed(self.text),
        }
    }
}

/// Printable ASCII needs no per-character entries. Other text indexes
/// graphemes and escapes in the original source.
pub(crate) struct Text(Option<Vec<Unit>>);

impl Text {
    #[cfg(test)]
    pub(crate) fn new(source: &str) -> Self {
        Self::spelling(source, &Spell::new())
    }

    /// Whether any part of the source in `range` is spelled out as code
    /// points (escaped) rather than drawn.
    pub(crate) fn spells_within(&self, range: Range<usize>) -> bool {
        let Some(units) = &self.0 else {
            return false;
        };
        let first = units.partition_point(|unit| (unit.end as usize) <= range.start);
        let mut start = first
            .checked_sub(1)
            .map_or(0, |previous| units[previous].end as usize);
        for unit in &units[first..] {
            if start >= range.end {
                break;
            }
            if unit.kind == Kind::Escape {
                return true;
            }
            start = unit.end as usize;
        }
        false
    }

    /// The exact spelling as rows (`permission::exact`): printable ASCII
    /// as itself, a line break as its marker that ends the row, every
    /// other code point and a space at either end as its marker.
    pub(crate) fn exact(source: &str) -> Self {
        let (lead, trail) = super::exact::edges(source);
        let mut units = Vec::with_capacity(source.len());
        for (at, character) in source.char_indices() {
            let end = (at + character.len_utf8()) as u32;
            match (
                character,
                super::exact::spell(character, at < lead || at >= trail),
            ) {
                ('\n', _) => units.push(Unit {
                    end,
                    cells: LINE_BREAK_CELLS as u8,
                    kind: Kind::LineBreak,
                }),
                (_, super::exact::Spelled::Itself(_)) => units.push(Unit {
                    end,
                    cells: 1,
                    kind: Kind::Text,
                }),
                (_, super::exact::Spelled::Marker(_)) => {
                    push_escapes(&mut units, at, &source[at..end as usize]);
                }
            }
        }
        Self(Some(units))
    }

    /// The plan with each code point in `spell` drawn as its marker at
    /// every occurrence (`ambiguous`, `every_marked`).
    pub(crate) fn spelling(source: &str, spell: &Spell) -> Self {
        // Leading and trailing white space is named, so a value padded with
        // spaces never draws like one without. Line breaks have markers.
        let lead = source.len() - source.trim_start_matches(char::is_whitespace).len();
        let trail = source.trim_end_matches(char::is_whitespace).len();
        if source.is_ascii()
            && !source.bytes().any(|b| (b < b' ' && b != b'\n') || b == 127)
            && !source[..lead].contains(' ')
            && !source[trail..].contains(' ')
        {
            return Self(None);
        }
        let mut units = Vec::new();
        for (at, cluster) in source.grapheme_indices(true) {
            if (at < lead || at >= trail) && !cluster.contains('\n') {
                push_escapes(&mut units, at, cluster);
            } else {
                push_cluster(&mut units, at, cluster, spell);
            }
        }
        Self(Some(units))
    }

    /// Apply the font's coverage before wrapping. The widths of the
    /// resulting graphemes and escapes do not depend on font advances.
    pub(crate) fn with_fallback(
        &self,
        source: &str,
        mut supports: impl FnMut(Piece<'_>) -> bool,
    ) -> Option<Self> {
        let units = self.0.as_deref()?;
        let mut changed = None;
        let mut start = 0;
        for (index, &unit) in units.iter().enumerate() {
            let piece = at(source, start, unit);
            let end = unit.end as usize;
            if matches!(unit.kind, Kind::Text | Kind::OrphanMark)
                && !piece.text.is_ascii()
                && !supports(piece)
            {
                let output = changed.get_or_insert_with(|| units[..index].to_vec());
                push_escapes(output, start, &source[start..end]);
            } else if let Some(output) = &mut changed {
                output.push(unit);
            }
            start = end;
        }
        changed.map(|units| Self(Some(units)))
    }

    pub(crate) fn display<'a>(&self, source: &'a str) -> Cow<'a, str> {
        let Some(units) = &self.0 else {
            return if source.contains('\n') {
                Cow::Owned(source.replace('\n', "⟨LF⟩\n"))
            } else {
                Cow::Borrowed(source)
            };
        };
        if !units.iter().any(|unit| unit.kind != Kind::Text) {
            return Cow::Borrowed(source);
        }
        let mut display = String::with_capacity(source.len());
        let mut start = 0;
        for &unit in units {
            display.push_str(&at(source, start, unit).display());
            if unit.kind == Kind::LineBreak {
                display.push('\n');
            }
            start = unit.end as usize;
        }
        Cow::Owned(display)
    }

    pub(crate) fn wrap(&self, source: &str, columns: usize) -> Vec<Row> {
        let columns = columns.max(MAX_CELLS);
        let mut rows = Vec::new();
        if let Some(units) = &self.0 {
            wrap_units(source, units, columns, &mut rows);
        } else {
            let mut start = 0;
            for line in source.split_inclusive('\n') {
                let body = line.strip_suffix('\n').unwrap_or(line);
                ascii_rows(body.as_bytes(), start, columns, &mut rows);
                start += line.len();
                if body.len() != line.len() {
                    ascii_line_break(&mut rows, start, columns);
                }
            }
        }
        if source.is_empty() || source.ends_with('\n') {
            rows.push(Row {
                source: source.len()..source.len(),
                cells: 0,
                units: 0..0,
            });
        }
        rows
    }

    pub(crate) fn pieces<'a>(
        &'a self,
        source: &'a str,
        row: &'a Row,
    ) -> impl Iterator<Item = Piece<'a>> {
        let body = if self.0.is_none() {
            &source[row.source.clone()]
        } else {
            ""
        };
        let ascii = body.bytes().enumerate().map(move |(i, byte)| {
            let (kind, cells) = if byte == b'\n' {
                (Kind::LineBreak, LINE_BREAK_CELLS)
            } else {
                (Kind::Text, 1)
            };
            Piece {
                start: row.source.start + i,
                text: &body[i..i + 1],
                cells,
                kind,
            }
        });
        let units = self
            .0
            .as_ref()
            .map_or(&[][..], |units| &units[row.units.clone()]);
        let unicode = units.iter().scan(row.source.start, move |start, &unit| {
            let piece = at(source, *start, unit);
            *start = unit.end as usize;
            Some(piece)
        });
        ascii.chain(unicode)
    }
}

fn at(source: &str, start: usize, unit: Unit) -> Piece<'_> {
    Piece {
        start,
        text: &source[start..unit.end as usize],
        cells: unit.cells.into(),
        kind: unit.kind,
    }
}

fn push_cluster(units: &mut Vec<Unit>, mut start: usize, mut cluster: &str, spell: &Spell) {
    // A decomposed letter beside its composed form, and anything else the
    // review spells out whole (`Spell`), is drawn as code points.
    if cluster.len() > MAX_CLUSTER_BYTES || spell.spells_cluster(cluster) {
        push_escapes(units, start, cluster);
        return;
    }
    while !cluster.is_empty() {
        let prefix = unicode::literal_prefix(cluster, spell);
        if prefix > 0 {
            let text = &cluster[..prefix];
            let kind = match text.chars().next() {
                Some('\n') => Kind::LineBreak,
                Some(c) if unicode::mark(c) => Kind::OrphanMark,
                _ => Kind::Text,
            };
            let cells = if kind == Kind::LineBreak {
                LINE_BREAK_CELLS as u8
            } else {
                text.width().clamp(1, 2) as u8
            };
            start += prefix;
            units.push(Unit {
                end: start as u32,
                cells,
                kind,
            });
            cluster = &cluster[prefix..];
        } else if let Some(character) = cluster.chars().next() {
            let bytes = character.len_utf8();
            push_escapes(units, start, &cluster[..bytes]);
            start += bytes;
            cluster = &cluster[bytes..];
        }
    }
}

fn push_escapes(units: &mut Vec<Unit>, base: usize, text: &str) {
    for (offset, character) in text.char_indices() {
        let cells = match character {
            '\t' => 5,
            '\0'..='\u{ffff}' => 8,
            '\u{10000}'..='\u{fffff}' => 9,
            _ => 10,
        };
        units.push(Unit {
            end: (base + offset + character.len_utf8()) as u32,
            cells,
            kind: Kind::Escape,
        });
    }
}

fn ascii_rows(line: &[u8], base: usize, columns: usize, rows: &mut Vec<Row>) {
    if line.is_empty() {
        rows.push(Row {
            source: base..base,
            cells: 0,
            units: 0..0,
        });
        return;
    }
    let mut at = 0;
    while at < line.len() {
        let mut end = (at + columns).min(line.len());
        if end < line.len()
            && let Some(space) = line[at..end].iter().rposition(|&b| b == b' ')
        {
            end = at + space + 1;
        }
        rows.push(Row {
            source: base + at..base + end,
            cells: end - at,
            units: 0..0,
        });
        at = end;
    }
}

fn ascii_line_break(rows: &mut Vec<Row>, end: usize, columns: usize) {
    if let Some(last) = rows.last_mut()
        && last.cells + LINE_BREAK_CELLS <= columns
    {
        last.source.end = end;
        last.cells += LINE_BREAK_CELLS;
    } else {
        rows.push(Row {
            source: end - 1..end,
            cells: LINE_BREAK_CELLS,
            units: 0..0,
        });
    }
}

fn wrap_units(source: &str, units: &[Unit], columns: usize, rows: &mut Vec<Row>) {
    let mut start = 0;
    let mut byte = 0;
    while start < units.len() {
        let (mut end, mut used) = (start, 0);
        let mut after_space = None;
        for unit in &units[start..] {
            let wide = usize::from(unit.cells);
            if used + wide > columns {
                if unit.kind != Kind::LineBreak {
                    (end, used) = after_space.unwrap_or((end, used));
                }
                break;
            }
            used += wide;
            end += 1;
            if unit.kind == Kind::LineBreak {
                break;
            }
            if unit.kind == Kind::Text
                && source.as_bytes().get(unit.end as usize - 1) == Some(&b' ')
            {
                after_space = Some((end, used));
            }
        }
        let next = units[end - 1].end as usize;
        rows.push(Row {
            source: byte..next,
            cells: used,
            units: start..end,
        });
        (start, byte) = (end, next);
    }
}

/// The review's spelling of a whole value on one line.
pub(crate) struct Spelled {
    pub(crate) text: String,
    /// Ranges of `text` whose source is marked.
    pub(crate) marks: Vec<Range<usize>>,
    /// Ranges of `text` that are markers (`⟨U+…⟩`, `⟨TAB⟩`, `⟨LF⟩`, `◌`),
    /// drawn in a style plain text never has.
    pub(crate) markers: Vec<Range<usize>>,
    /// How many clusters not in form C are spelled out as code points
    /// rather than drawn.
    pub(crate) uncomposed_spelled: usize,
}

/// The review's spelling of a whole value on one line (line breaks become
/// `⟨LF⟩`), with its marked and marker ranges.
pub(crate) fn spelled(source: &str, notes: &Notes, spell: &Spell) -> Spelled {
    if source.is_empty() {
        return Spelled {
            text: EMPTY.to_owned(),
            marks: Vec::new(),
            markers: std::iter::once(0..EMPTY.len()).collect(),
            uncomposed_spelled: 0,
        };
    }
    let text = Text::spelling(source, spell);
    let uncomposed_spelled = notes
        .uncomposed_at()
        .iter()
        .filter(|cluster| text.spells_within((*cluster).clone()))
        .count();
    let Some(units) = &text.0 else {
        let mut markers = Vec::new();
        let mut spelling = String::with_capacity(source.len());
        for line in source.split_inclusive('\n') {
            let body = line.strip_suffix('\n').unwrap_or(line);
            spelling.push_str(body);
            if body.len() != line.len() {
                markers.push(spelling.len()..spelling.len() + LINE_BREAK.len());
                spelling.push_str(LINE_BREAK);
            }
        }
        return Spelled {
            text: spelling,
            marks: Vec::new(),
            markers,
            uncomposed_spelled,
        };
    };
    let mut spelling = String::with_capacity(source.len());
    let mut drawn: Vec<Range<usize>> = Vec::new();
    let mut markers: Vec<Range<usize>> = Vec::new();
    let mut marks = notes.marks(0).peekable();
    let mut start = 0;
    for &unit in units {
        let piece = at(source, start, unit);
        let from = spelling.len();
        spelling.push_str(&piece.display());
        match piece.kind {
            Kind::Escape | Kind::LineBreak => markers.push(from..spelling.len()),
            Kind::OrphanMark => markers.push(from..from + '\u{25cc}'.len_utf8()),
            Kind::Text => {}
        }
        while marks.peek().is_some_and(|mark| mark.end <= piece.start) {
            marks.next();
        }
        if marks
            .peek()
            .is_some_and(|mark| mark.start < piece.start + piece.text.len())
        {
            match drawn.last_mut() {
                Some(previous) if previous.end == from => previous.end = spelling.len(),
                _ => drawn.push(from..spelling.len()),
            }
        }
        start = unit.end as usize;
    }
    Spelled {
        text: spelling,
        marks: drawn,
        markers,
        uncomposed_spelled,
    }
}

pub(crate) fn window(first: usize, last: usize, margin: usize, count: usize) -> Range<usize> {
    first.saturating_sub(margin).min(count)..last.saturating_add(margin).min(count)
}

#[cfg(test)]
mod tests;
