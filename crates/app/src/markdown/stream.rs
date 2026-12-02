//! A reply split for drawing while it streams: the finished top-level
//! blocks, drawn by a text view that only ever grows by whole blocks, and
//! the tail, drawn by a second text view from the mended text of the last
//! block. Pure data; the view keeps one per message and feeds it the text
//! received so far.
//!
//! A top-level block is finished once another top-level block starts
//! after it: nothing later can change it (reference definitions aside,
//! which the view applies when the reply ends). The two views meet only
//! between two blocks whose spacing does not depend on their neighbour
//! (no heading, rule or definition on either side), so a block lays out
//! the same in either view and does not move when it settles. The tail
//! is therefore the last block plus the finished blocks kept beside it
//! because a heading or rule sits next to them.

use markdown::mdast::Node;

use super::{literal, mend, syntax};

/// How a block's spacing depends on its neighbours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    /// A list, quote, code block, table or math block: no space above it,
    /// a paragraph gap below it.
    Plain,
    /// Spaced as a plain block, but while it grows it may still turn into
    /// a setext heading.
    Paragraph,
    /// A heading, rule or definition: its space depends on the block
    /// before or after it.
    Spaced,
}

#[derive(Clone, Debug)]
struct Block {
    /// Where the block starts in the source.
    start: usize,
    kind: Kind,
    /// The block's source as the view is given it.
    display: String,
}

/// What one update hands the two views.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Update {
    /// Text to append to the finished blocks' view.
    pub(super) settle: String,
    /// The tail's whole text.
    pub(super) tail: String,
    /// Bytes this update read with the parser.
    pub(super) parsed: usize,
}

#[derive(Clone, Debug, Default)]
pub(super) struct Stream {
    /// Source bytes handed to the finished blocks' view.
    settled: usize,
    /// The kind of the last block in that view.
    settled_last: Option<Kind>,
    /// Where the last top-level block starts in the source.
    last: usize,
    /// Finished blocks not yet in that view.
    kept: Vec<Block>,
}

impl Stream {
    /// Bring the split up to date with `text`, which extends every text
    /// given before. Work is proportional to the last block and what
    /// arrived, not to the reply.
    pub(super) fn update(&mut self, text: &str, streaming: bool) -> Update {
        let region = &text[self.last..];
        let root = syntax::parse(region);
        let mut parsed = region.len();
        let children = root.as_ref().and_then(Node::children).map(Vec::as_slice);
        let starts = block_starts(children.unwrap_or_default());
        for (index, pair) in starts.windows(2).enumerate() {
            let child = children.and_then(|children| children.get(index));
            self.kept
                .push(block(region, self.last, pair[0]..pair[1], child));
        }
        let last_start = starts.last().copied().unwrap_or(0);
        self.last += last_start;
        if !streaming {
            let last = children.and_then(|children| children.last());
            let display = literal_display(region, last_start..region.len(), last);
            let mut settle = self.take(self.kept.len());
            settle.push_str(&display);
            self.settled = text.len();
            self.last = text.len();
            self.settled_last = None;
            return Update {
                settle,
                tail: String::new(),
                parsed,
            };
        }
        let mended = mend::mend(&text[self.last..]);
        parsed += mended.parsed;
        let settle_count = self.settle_count(mended.last);
        let settle = self.take(settle_count);
        let mut tail: String = self
            .kept
            .iter()
            .map(|block| block.display.as_str())
            .collect();
        tail.push_str(&mended.text);
        Update {
            settle,
            tail,
            parsed,
        }
    }

    /// How many kept blocks settle: the most for which both blocks around
    /// the new meeting point have plain spacing. The growing block opens
    /// the tail only when it draws something that cannot change its
    /// spacing any more: not a paragraph, which a setext underline turns
    /// into a heading.
    fn settle_count(&self, growing: Option<Kind>) -> usize {
        let plain = |kind: Kind| kind != Kind::Spaced;
        (1..=self.kept.len())
            .rev()
            .find(|&count| {
                let before = self.kept[count - 1].kind;
                let after = match self.kept.get(count) {
                    Some(block) => plain(block.kind),
                    None => growing == Some(Kind::Plain),
                };
                plain(before) && after
            })
            .unwrap_or(0)
    }

    fn take(&mut self, count: usize) -> String {
        let blocks: Vec<Block> = self.kept.drain(..count).collect();
        if let Some(block) = blocks.last() {
            self.settled_last = Some(block.kind);
            self.settled = self.kept.first().map_or(self.last, |next| next.start);
        }
        blocks.into_iter().map(|block| block.display).collect()
    }

    /// Where the last top-level block starts in the source.
    #[cfg(test)]
    pub(super) fn last(&self) -> usize {
        self.last
    }
}

/// Where each top-level block starts, the first at 0 so blank lines before
/// it stay with it.
fn block_starts(children: &[Node]) -> Vec<usize> {
    let mut starts: Vec<usize> = children
        .iter()
        .filter_map(|child| syntax::span(child).map(|range| range.start))
        .collect();
    if let Some(first) = starts.first_mut() {
        *first = 0;
    }
    starts
}

fn block(region: &str, base: usize, range: std::ops::Range<usize>, node: Option<&Node>) -> Block {
    Block {
        start: base + range.start,
        kind: node.map_or(Kind::Spaced, kind),
        display: literal_display(region, range, node),
    }
}

/// The bytes `range` of `region`, with the character references `node`
/// (parsed from `region`) holds marked to draw as written.
fn literal_display(region: &str, range: std::ops::Range<usize>, node: Option<&Node>) -> String {
    let text = &region[range.clone()];
    let Some(node) = node else {
        return literal::source(text).into_owned();
    };
    let marks: Vec<usize> = literal::references(region, node, 0)
        .into_iter()
        .filter(|at| range.contains(at))
        .map(|at| at - range.start)
        .collect();
    literal::apply(text, &marks).into_owned()
}

pub(super) fn kind(node: &Node) -> Kind {
    match node {
        Node::Paragraph(_) => Kind::Paragraph,
        Node::List(_) | Node::Blockquote(_) | Node::Code(_) | Node::Table(_) | Node::Math(_) => {
            Kind::Plain
        }
        _ => Kind::Spaced,
    }
}

#[cfg(any(test, feature = "snapshots"))]
pub(crate) mod replies;
#[cfg(test)]
mod tests;
