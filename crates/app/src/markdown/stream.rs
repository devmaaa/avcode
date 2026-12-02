//! Divide the streaming preview at completed top-level blocks. The last
//! block may still change, so only that block and the new bytes go back
//! through the parser. A fence has its own incremental preview scanner.

mod fence;

use markdown::mdast::Node;

use self::fence::Fence;
use super::{literal, mend, syntax};

/// The spacing above and below a top-level block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Plain,
    Heading(u8),
    Rule,
    Hidden,
    /// These pieces join inside the same code block's well.
    FenceStart,
    FenceMiddle,
    FenceEnd,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Piece {
    pub(super) display: String,
    pub(super) kind: Kind,
}

#[derive(Debug, Default)]
pub(super) struct Update {
    pub(super) settled: Vec<Piece>,
    pub(super) tail: Option<Piece>,
    /// Bytes this update read with the Markdown parser.
    pub(super) parsed: usize,
}

#[derive(Debug, Default)]
pub(super) struct Stream {
    /// Start of the growing top-level block, or the end of a closed fence.
    last: usize,
    fence: Option<Fence>,
}

impl Stream {
    /// `text` extends the source given before, within the same message part.
    pub(super) fn update(&mut self, text: &str) -> Update {
        let mut update = Update::default();
        if self.fence.is_some() && !self.advance_fence(text, &mut update) {
            return update;
        }
        if self.last == text.len() {
            return update;
        }

        let region = &text[self.last..];
        update.parsed += region.len();
        let root = if region.contains('<') {
            syntax::inline_html(region)
        } else {
            syntax::parse(region)
        };
        let starts = starts(root.as_ref());
        for ((start, node), (end, _)) in starts.iter().zip(starts.iter().skip(1)) {
            let written = &region[*start..*end];
            let (display, work) = literal::prepared(written);
            update.parsed += work;
            update.settled.push(Piece {
                display: display.into_owned(),
                kind: kind(node),
            });
        }
        if let Some((start, _)) = starts.last() {
            self.last += start;
        }
        if let Some((start, node @ Node::Code(_))) = starts.last()
            && let Some(span) = syntax::span(node)
            && let Some(fence) = Fence::opening(text, self.last + span.start - start)
        {
            self.fence = Some(fence);
            self.advance_fence(text, &mut update);
            return update;
        }

        let mended = mend::mend(&text[self.last..]);
        update.parsed += mended.parsed;
        update.tail = mended.last.map(|kind| Piece {
            display: mended.text,
            kind,
        });
        update
    }

    fn advance_fence(&mut self, text: &str, update: &mut Update) -> bool {
        let Some(fence) = &mut self.fence else {
            return true;
        };
        if let Some(end) = fence.advance(text, update) {
            self.last = end;
            self.fence = None;
            return true;
        }
        false
    }

    #[cfg(test)]
    pub(super) fn last(&self) -> usize {
        self.last
    }
}

fn starts(root: Option<&Node>) -> Vec<(usize, &Node)> {
    let mut starts: Vec<_> = root
        .and_then(Node::children)
        .into_iter()
        .flatten()
        .filter_map(|node| Some((syntax::span(node)?.start, node)))
        .collect();
    if let Some((first, _)) = starts.first_mut() {
        *first = 0;
    }
    starts
}

pub(super) fn kind(node: &Node) -> Kind {
    match node {
        Node::Heading(heading) => Kind::Heading(heading.depth),
        Node::ThematicBreak(_) => Kind::Rule,
        Node::Definition(_) => Kind::Hidden,
        _ => Kind::Plain,
    }
}

#[cfg(any(test, feature = "snapshots"))]
pub(crate) mod replies;
#[cfg(test)]
mod tests;
