//! Incremental Markdown preview. Closed blocks and the completed children
//! of a growing container leave the parse window. Unfinished indivisible
//! blocks are repainted at increasing source intervals within a part.

mod containers;
mod fence;

use std::borrow::Cow;

use markdown::mdast::Node;

use self::containers::Continuation;
use self::fence::Fence;
use super::{literal, mend, syntax};

/// Leave ordinary short blocks responsive. Longer containers get one
/// parse window per batch, independent of the length already settled.
const BATCH: usize = 384;
/// An indivisible block is refreshed when it doubles, or receives another
/// 4 KiB, whichever comes first. Each parse reads at most one display part.
const MAX_REFRESH_BYTES: usize = 4 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Plain,
    Heading(u8),
    Rule,
    Hidden,
    Continuation,
    TableRows,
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
    pub(super) keep_tail: bool,
    pub(super) parsed: usize,
}

#[derive(Debug, Default)]
pub(super) struct Stream {
    /// First source byte still in the parse window.
    last: usize,
    next_at: usize,
    continuation: Continuation,
    fence: Option<Fence>,
}

impl Stream {
    /// `text` extends the same message part.
    pub(super) fn update(&mut self, text: &str) -> Update {
        if text.len() < self.next_at {
            return Update {
                keep_tail: true,
                ..Update::default()
            };
        }
        let mut update = Update::default();
        if self.fence.is_some() && !self.advance_fence(text, &mut update) {
            return update;
        }
        if self.last == text.len() {
            return update;
        }

        let region = self.region(text);
        update.parsed += region.len();
        let root = if region.contains('<') {
            syntax::inline_html(&region)
        } else {
            syntax::parse(&region)
        };
        let starts = starts(root.as_ref());
        let last_start = self.settle_blocks(&region, &starts, &mut update);
        if let Some((start, node @ Node::Code(_))) = starts.last()
            && self.continuation.prefix.is_empty()
            && let Some(span) = syntax::span(node)
            && let Some(fence) = Fence::opening(text, self.last + span.start - start)
        {
            self.fence = Some(fence);
            self.advance_fence(text, &mut update);
            return update;
        }

        self.update_tail(
            text,
            &region[last_start..],
            root.as_ref().filter(|_| last_start == 0),
            &mut update,
        );
        update
    }

    fn region<'a>(&self, text: &'a str) -> Cow<'a, str> {
        let source = &text[self.last..];
        if self.continuation.prefix.is_empty() {
            Cow::Borrowed(source)
        } else {
            Cow::Owned(format!("{}{source}", self.continuation.prefix))
        }
    }

    fn settle_blocks(
        &mut self,
        region: &str,
        starts: &[(usize, &Node)],
        update: &mut Update,
    ) -> usize {
        let prefix = self.continuation.prefix.len();
        for ((start, node), (end, _)) in starts.iter().zip(starts.iter().skip(1)) {
            let written = &region[*start..*end];
            if *start == 0 {
                self.settle(written, kind(node), update);
            } else {
                settle(written, kind(node), update);
            }
        }
        let start = starts.last().map_or(0, |(start, _)| *start);
        if start > 0 {
            self.last += start.saturating_sub(prefix);
            self.continuation = Continuation::default();
        }
        start
    }

    fn update_tail(&mut self, text: &str, region: &str, root: Option<&Node>, update: &mut Update) {
        let active_bytes = text.len() - self.last;
        let cut = if active_bytes >= BATCH {
            root.and_then(|root| root.children()?.last())
                .and_then(|point| containers::cut(region, point, &self.continuation))
                .filter(|cut| cut.at > self.continuation.prefix.len())
        } else {
            None
        };
        if let Some(cut) = cut {
            self.settle(&region[..cut.at], Kind::Plain, update);
            self.last += cut.at - self.continuation.prefix.len();
            self.continuation = cut.next;
            self.next_at = text.len() + BATCH;
            self.mend_tail(&self.region(text), None, update);
        } else {
            self.next_at = if active_bytes >= BATCH {
                text.len() + active_bytes.min(MAX_REFRESH_BYTES)
            } else {
                text.len()
            };
            self.mend_tail(region, root, update);
        }
    }

    fn mend_tail(&self, region: &str, root: Option<&Node>, update: &mut Update) {
        let display = self.continuation.display(region);
        let mended = match (root, &display) {
            (Some(root), Cow::Borrowed(written)) if !written.contains('<') => {
                mend::from_parsed(written, root)
            }
            _ => mend::mend(&display),
        };
        update.parsed += mended.parsed;
        update.tail = mended.last.map(|kind| Piece {
            display: mended.text,
            kind: self.continuation.kind(kind),
        });
    }

    fn settle(&self, written: &str, kind: Kind, update: &mut Update) {
        settle(
            &self.continuation.display(written),
            self.continuation.kind(kind),
            update,
        );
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

fn settle(written: &str, kind: Kind, update: &mut Update) {
    let (display, work) = literal::prepared(written);
    update.parsed += work;
    update.settled.push(Piece {
        display: display.into_owned(),
        kind,
    });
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

#[cfg(test)]
mod part_work_tests;
#[cfg(any(test, feature = "snapshots"))]
pub(crate) mod replies;
#[cfg(test)]
mod tests;
