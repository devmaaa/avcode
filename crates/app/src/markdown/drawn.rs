//! The text a message draws, as Find reads it: case-folded, one piece per
//! part the message is drawn in (a long message is drawn a part at a time),
//! each read with `shown::text` from the same parse the view draws. An
//! occurrence split between two parts is in neither, as on screen. Pieces
//! already read are kept while the message grows, and counts are kept per
//! part, so Find never reads the message again to move to the next result.

use std::borrow::Cow;
use std::ops::{ControlFlow, Range};

use super::parts::Parts;
use super::{shown, source};

/// A message as its row hands it to `markdown::message`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Source<'a> {
    pub(crate) text: &'a str,
    /// The fence opening drawn before a continued answer.
    pub(crate) opening: &'a str,
    pub(crate) user: bool,
    /// Changes when the text is replaced rather than extended.
    pub(crate) revision: usize,
}

/// The drawn text of one message, part by part.
#[derive(Debug, Default)]
pub(crate) struct Drawn {
    revision: usize,
    opening: String,
    user: bool,
    parts: Parts,
    /// The folded text each part draws, and the message byte it ends at.
    pieces: Vec<(String, usize)>,
    /// The query the counts are for, and the count of each piece so far.
    counted: Option<(String, Vec<usize>)>,
    /// Bytes of drawn text read for counting, for the tests that keep
    /// moving between results free of reading.
    #[cfg(test)]
    pub(crate) read: usize,
    /// Parts read with the Markdown parser, for the same tests.
    #[cfg(test)]
    pub(crate) parsed: usize,
}

impl Drawn {
    /// Brings the pieces up to date with `source`. A replaced text, or a
    /// changed opening or kind, is read again whole; a text that grew is
    /// read from the first part that changed.
    pub(crate) fn update(&mut self, source: Source<'_>) {
        if self.revision != source.revision
            || self.opening != source.opening
            || self.user != source.user
        {
            *self = Self {
                revision: source.revision,
                opening: source.opening.to_owned(),
                user: source.user,
                #[cfg(test)]
                read: self.read,
                #[cfg(test)]
                parsed: self.parsed,
                ..Self::default()
            };
        }
        if !source::needs_parts(source.text) {
            // Text only grows under one revision: the same length is the
            // same text.
            if let [(_, end)] = self.pieces.as_slice()
                && *end == source.text.len()
            {
                return;
            }
            let piece = drawn_piece(&format!("{}{}", source.opening, source.text), source.user);
            #[cfg(test)]
            {
                self.parsed += 1;
            }
            self.keep_from(0, vec![(piece, source.text.len())]);
            return;
        }
        self.parts.extend(source.text);
        let count = self.parts.count();
        let first = (0..count)
            .find(|&index| {
                let part = self.parts.part(source.text, index);
                self.pieces
                    .get(index)
                    .is_none_or(|(_, end)| *end != part.offset + part.text.len())
            })
            .unwrap_or(count);
        let pieces = (first..count)
            .map(|index| {
                let part = self.parts.part(source.text, index);
                let opening = if index == 0 {
                    source.opening
                } else {
                    part.opening
                };
                let piece = drawn_piece(&format!("{opening}{}", part.text), source.user);
                (piece, part.offset + part.text.len())
            })
            .collect::<Vec<_>>();
        #[cfg(test)]
        {
            self.parsed += pieces.len();
        }
        self.keep_from(first, pieces);
    }

    fn keep_from(&mut self, first: usize, pieces: Vec<(String, usize)>) {
        self.pieces.truncate(first);
        self.pieces.extend(pieces);
        if let Some((_, counts)) = &mut self.counted {
            counts.truncate(first);
        }
    }

    /// How many times each part draws `query` (folded).
    pub(crate) fn counts(&mut self, query: &str) -> &[usize] {
        if self
            .counted
            .as_ref()
            .is_none_or(|(counted, _)| counted != query)
        {
            self.counted = Some((query.to_owned(), Vec::new()));
        }
        let Some((_, counts)) = &mut self.counted else {
            return &[];
        };
        for (piece, _) in &self.pieces[counts.len()..] {
            #[cfg(test)]
            {
                self.read += piece.len();
            }
            counts.push(if query.is_empty() {
                0
            } else {
                piece.matches(query).count()
            });
        }
        counts
    }
}

/// The folded text one part draws.
fn drawn_piece(markdown: &str, user: bool) -> String {
    let markdown = if user {
        source::user(markdown)
    } else {
        Cow::Borrowed(markdown)
    };
    shown::text(&markdown).to_lowercase()
}

/// Occurrence `ordinal` of the folded `query` in `text`, a part's drawn
/// text, as boundaries in `text`.
pub(crate) fn nth(text: &str, query: &str, ordinal: usize) -> Option<Range<usize>> {
    let mut left = ordinal;
    let mut found = None;
    folded_matches(text, query, |range| {
        if left == 0 {
            found = Some(range);
            return ControlFlow::Break(());
        }
        left -= 1;
        ControlFlow::Continue(())
    });
    found
}

/// Visits case-folded matches of `query`, mapped back to `text` in one pass.
fn folded_matches(text: &str, query: &str, mut visit: impl FnMut(Range<usize>) -> ControlFlow<()>) {
    if query.is_empty() {
        return;
    }
    let folded = text.to_lowercase();
    if text.is_ascii() {
        for (start, matching) in folded.match_indices(query) {
            if visit(start..start + matching.len()).is_break() {
                return;
            }
        }
        return;
    }
    let mut chars = text.char_indices().peekable();
    let mut folded_offset = 0;
    for (start, matching) in folded.match_indices(query) {
        let end = start + matching.len();
        let mut source_start = None;
        while let Some(&(index, character)) = chars.peek() {
            let next = folded_offset + character.to_lowercase().map(char::len_utf8).sum::<usize>();
            if next > start && source_start.is_none() {
                source_start = Some(index);
            }
            if next >= end {
                if let Some(from) = source_start
                    && visit(from..index + character.len_utf8()).is_break()
                {
                    return;
                }
                if next == end {
                    chars.next();
                    folded_offset = next;
                }
                break;
            }
            chars.next();
            folded_offset = next;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown::source::DISPLAY_BYTES;

    fn source(text: &str) -> Source<'_> {
        Source {
            text,
            opening: "",
            user: false,
            revision: 0,
        }
    }

    fn counts(text: &str, query: &str) -> Vec<usize> {
        let mut drawn = Drawn::default();
        drawn.update(source(text));
        drawn.counts(query).to_vec()
    }

    #[test]
    fn only_drawn_occurrences_count() {
        for (text, expected) in [
            // The destination is not drawn, balanced parentheses and all.
            ("[label](https://example.test/(part)needle)\n", 0),
            // A double-backtick span draws its comment as written.
            ("``<!-- needle -->``\n", 1),
            // Tags and comments are drawn as written.
            ("<!-- needle -->\n", 1),
            ("before <!-- a\nneedle\n--> after needle\n", 2),
            ("<span title=\"needle\">needle</span>\n", 2),
            ("[ref]: https://example.test/needle\n", 0),
            ("```html\n<!-- needle -->\n```\n", 1),
            ("<https://needle.test>\n", 1),
            ("NEEDLE and needle\n", 2),
        ] {
            assert_eq!(
                counts(text, "needle").iter().sum::<usize>(),
                expected,
                "{text:?}"
            );
        }
    }

    #[test]
    fn an_occurrence_split_between_parts_is_in_neither() {
        let mut text = "a".repeat(DISPLAY_BYTES - 3);
        text.push_str("needle and needle again");
        text.push_str(&"b".repeat(DISPLAY_BYTES));
        text.push('\n');
        assert_eq!(counts(&text, "needle"), [0, 1, 0]);
    }

    #[test]
    fn a_growing_message_reads_only_its_changed_parts() {
        let line = "needle in a line of prose\n";
        let mut text = line.repeat(2_000);
        let mut drawn = Drawn::default();
        drawn.update(source(&text));
        let total: usize = drawn.counts("needle").iter().sum();
        assert_eq!(total, 2_000);
        let read = drawn.read;
        text.push_str("one more needle\n");
        drawn.update(source(&text));
        assert_eq!(drawn.counts("needle").iter().sum::<usize>(), 2_001);
        // Only the last part was read again.
        assert!(
            drawn.read - read <= DISPLAY_BYTES + 64,
            "{}",
            drawn.read - read
        );
    }

    #[test]
    fn folded_matches_keep_source_boundaries() {
        assert_eq!(nth("a İ next", "next", 0), Some(5..9));
        assert_eq!(nth("RePlay replay ÉCOLE école", "école", 1), Some(21..27));
        assert_eq!(nth("x needle", "needle", 1), None);
    }
}
