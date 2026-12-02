//! Inline openers at the growing end that have no closer yet.
//!
//! The parser leaves an opener without a closer in a text node. Only such
//! openers in the last open inline container (a paragraph, a heading or a
//! table cell that can still grow) can still close; one inside a finished
//! construct never pairs with anything, so it is drawn as written.

use markdown::mdast::Node;

use super::{Edit, last_leaf};
use crate::markdown::syntax;

pub(super) fn edits(text: &str, root: &Node) -> Vec<Edit> {
    let Some(container) = last_leaf(root).filter(|node| open(text, node)) else {
        return Vec::new();
    };
    let Some(end) = syntax::span(container).map(|range| range.end) else {
        return Vec::new();
    };
    let mut edits = Vec::new();
    for child in container.children().into_iter().flatten() {
        let Node::Text(_) = child else {
            continue;
        };
        let Some(range) = syntax::span(child) else {
            continue;
        };
        if scan(text, range, end, &mut edits) {
            break;
        }
    }
    edits
}

/// Whether `node` holds inline text that later text can still extend.
fn open(text: &str, node: &Node) -> bool {
    let Some(range) = syntax::span(node) else {
        return false;
    };
    let after = &text[range.end..];
    let breaks = after.matches('\n').count();
    match node {
        Node::Paragraph(_) => breaks <= 1 && after.trim().is_empty(),
        Node::Heading(_) | Node::TableCell(_) => breaks == 0 && after.trim().is_empty(),
        _ => false,
    }
}

/// Finds the openers in the text node at `range`; `end` is where its
/// container ends. Returns whether the rest of the container was made
/// literal, which ends the search.
fn scan(text: &str, range: std::ops::Range<usize>, end: usize, edits: &mut Vec<Edit>) -> bool {
    let bytes = text.as_bytes();
    let mut at = range.start;
    while at < range.end {
        let byte = bytes[at];
        if byte == b'\\' {
            at += 2;
            continue;
        }
        let run = bytes[at..range.end]
            .iter()
            .take_while(|&&b| b == byte)
            .count();
        match byte {
            b'`' => {
                // A code span's text is drawn plain and literal until the
                // span closes.
                edits.push(Edit::Hide(at..at + run));
                edits.push(Edit::Literal(at + run..end));
                return true;
            }
            b'*' | b'_' | b'~' if can_open(text, at, run, byte) => {
                edits.push(Edit::Hide(at..at + run));
            }
            b'[' => link(text, at, end, edits),
            _ => {}
        }
        at += run.max(1);
        while !text.is_char_boundary(at) {
            at += 1;
        }
    }
    false
}

/// Whether a delimiter run can open emphasis, strong or strike text, by
/// CommonMark's flanking rules.
fn can_open(text: &str, at: usize, run: usize, mark: u8) -> bool {
    if mark == b'~' && run > 2 {
        return false;
    }
    let before = text[..at].chars().next_back();
    let after = text[at + run..].chars().next();
    let space = |c: Option<char>| c.is_none_or(char::is_whitespace);
    let punctuation = |c: Option<char>| c.is_some_and(|c| c.is_ascii_punctuation());
    let left = !space(after) && (!punctuation(after) || space(before) || punctuation(before));
    let right = !space(before) && (!punctuation(before) || space(after) || punctuation(after));
    match mark {
        b'_' => left && (!right || punctuation(before)),
        _ => left,
    }
}

/// A `[` that may still start a link: hide its brackets, and a destination
/// still being written, so the link draws as its text.
fn link(text: &str, at: usize, end: usize, edits: &mut Vec<Edit>) {
    let image = at > 0 && text.as_bytes()[at - 1] == b'!';
    let Some(close) = matching(text, at, end, b'[', b']') else {
        edits.push(Edit::Hide(if image { at - 1..end } else { at..at + 1 }));
        return;
    };
    let rest = &text[close + 1..end];
    if rest.is_empty() {
        edits.push(Edit::Hide(if image { at - 1..end } else { at..at + 1 }));
        edits.push(Edit::Hide(close..close + 1));
    } else if rest.starts_with('(') && matching(text, close + 1, end, b'(', b')').is_none() {
        edits.push(Edit::Hide(if image { at - 1..end } else { at..at + 1 }));
        edits.push(Edit::Hide(close..end));
    }
}

/// The offset of the byte that closes the bracket at `at`, before `end`.
fn matching(text: &str, at: usize, end: usize, open: u8, close: u8) -> Option<usize> {
    let bytes = &text.as_bytes()[..end];
    let mut depth = 0usize;
    let mut index = at;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' => index += 1,
            byte if byte == open => depth += 1,
            byte if byte == close => {
                depth -= 1;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
        index += 1;
    }
    None
}
