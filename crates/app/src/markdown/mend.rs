//! The mend step: the text received so far of a reply's last block, made
//! into the Markdown to draw while the reply still streams. A construct
//! that is open at the end is drawn as far as it can be without changing
//! once it closes:
//!
//! - an open fence draws as a code block with what has arrived; a line
//!   that may still become its closing fence, or its opening line before
//!   the line ends, waits for its line break;
//! - an opener of emphasis, strong or strike text draws as plain text
//!   until its closer arrives; an open code span draws its text plain and
//!   literal; a half-written link draws as its text;
//! - a line that is still only block markers (`-`, `1.`, `#`, `>`, `|`,
//!   a fence, a rule) waits for its first word, and a line starting with
//!   `|` at the end of a paragraph waits for the line that decides whether
//!   it heads a table.
//!
//! The function is pure. The stored source is never changed; Copy message
//! copies it exactly.

mod inline;
mod lines;

use markdown::mdast::Node;

use super::stream::{Kind, kind};
use super::{literal, syntax};

/// Rounds of mending before giving up; each round removes or escapes at
/// least one character, and real text needs one or two.
pub(super) const ROUNDS: usize = 8;

/// One change the mend step makes to the text it draws.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Edit {
    /// Leave these bytes out.
    Hide(std::ops::Range<usize>),
    /// Draw every ASCII punctuation character in these bytes as written.
    Literal(std::ops::Range<usize>),
}

/// The mended text of a last block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Mended {
    pub(super) text: String,
    /// Bytes the parser read to find it.
    pub(super) parsed: usize,
    /// How the last block it draws is spaced; `None` when it draws none.
    pub(super) last: Option<Kind>,
}

/// The text to draw for `block`, the last top-level block of a reply that
/// is still streaming.
pub(super) fn mend(block: &str) -> Mended {
    let (marked, mut parsed) = literal::html(block);
    let mut text = marked.into_owned();
    for _ in 0..ROUNDS {
        parsed += text.len();
        let Some(root) = syntax::parse(&text) else {
            return Mended {
                text,
                parsed,
                last: Some(Kind::Plain),
            };
        };
        let held = lines::held(&text, &root);
        if held < text.len() {
            text.truncate(held);
            continue;
        }
        let edits = inline::edits(&text, &root);
        if edits.is_empty() {
            let last = root
                .children()
                .and_then(|children| children.last())
                .map(kind);
            return Mended {
                text: literal::text(&text, &root).into_owned(),
                parsed,
                last,
            };
        }
        text = apply(&text, &edits);
    }
    let (display, work) = literal::prepared(&text);
    Mended {
        text: display.into_owned(),
        parsed: parsed + work,
        last: Some(Kind::Plain),
    }
}

/// Reuse the block tree already read by the stream when no edit changes it.
pub(super) fn from_parsed(text: &str, root: &Node) -> Mended {
    if lines::held(text, root) < text.len() || !inline::edits(text, root).is_empty() {
        return mend(text);
    }
    Mended {
        text: literal::text(text, root).into_owned(),
        parsed: 0,
        last: root
            .children()
            .and_then(|children| children.last())
            .map(kind),
    }
}

fn apply(text: &str, edits: &[Edit]) -> String {
    let mut hidden = vec![false; text.len()];
    let mut literal = vec![false; text.len()];
    for edit in edits {
        match edit {
            Edit::Hide(range) => hidden[range.clone()].fill(true),
            Edit::Literal(range) => literal[range.clone()].fill(true),
        }
    }
    let mut out = String::with_capacity(text.len() + 8);
    for (at, character) in text.char_indices() {
        if hidden[at] {
            continue;
        }
        if literal[at] && character.is_ascii_punctuation() {
            out.push('\\');
        }
        out.push(character);
    }
    out
}

/// The node at the growing end: the last child, followed down through the
/// containers that hold it.
fn last_leaf(root: &Node) -> Option<&Node> {
    let mut node = root;
    loop {
        match node {
            Node::Root(_)
            | Node::List(_)
            | Node::ListItem(_)
            | Node::Blockquote(_)
            | Node::FootnoteDefinition(_)
            | Node::Table(_)
            | Node::TableRow(_) => node = node.children()?.last()?,
            _ => return Some(node),
        }
    }
}

#[cfg(test)]
mod tests;
