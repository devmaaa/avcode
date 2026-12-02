//! The text views of one message, kept while it is on screen: one for the
//! finished blocks, which only ever grows by whole blocks (the text view
//! then parses only its last block again), and one for the tail, the
//! mended last block (`stream`, `mend`). Until the finished blocks' view
//! has parsed what it was given, the tail view draws that text too, so a
//! block is never missing or drawn twice.

use gpui_kit::base::text::{TextViewState, TextViewStyle};
use gpui_kit::*;

use super::source;
use super::stream::Stream;

pub(super) struct Streamed {
    /// The source given last, and whether it was still streaming.
    source: String,
    streaming: bool,
    stream: Stream,
    settled: Entity<TextViewState>,
    /// Everything handed to `settled`.
    settled_text: String,
    /// Made when a tail is first drawn.
    tail: Option<Entity<TextViewState>>,
    /// The text handed to `tail` last.
    tail_given: String,
    /// The stream's tail after the finished blocks.
    tail_text: String,
    /// A whole parse of an ended reply that holds reference definitions,
    /// which replaces `settled` once it has landed: a definition can link
    /// text above it, which appending blocks does not see.
    fresh: Option<Entity<TextViewState>>,
    /// Whether anything was drawn yet: until then there is nothing for the
    /// tail to keep on screen while the finished blocks parse.
    drawn: bool,
}

/// The text views to draw for a message, in order, and the space between
/// them when there are two.
pub(super) struct Views {
    pub(super) settled: Option<Entity<TextViewState>>,
    pub(super) tail: Option<Entity<TextViewState>>,
    pub(super) gap: Rems,
}

impl Streamed {
    pub(super) fn new(cx: &mut App) -> Self {
        Self {
            source: String::new(),
            streaming: false,
            stream: Stream::default(),
            settled: cx.new(|cx| TextViewState::markdown("", cx)),
            settled_text: String::new(),
            tail: None,
            tail_given: String::new(),
            tail_text: String::new(),
            fresh: None,
            drawn: false,
        }
    }

    /// Brings the views up to date with `text`. A text that does not
    /// extend the last one, or that grew after its reply ended, starts
    /// over.
    pub(super) fn update(&mut self, text: &str, streaming: bool, cx: &mut App) {
        if text.len() == self.source.len() && streaming == self.streaming && text == self.source {
            return;
        }
        let grew_after_end = !self.streaming && !self.source.is_empty() && text != self.source;
        if grew_after_end || !text.starts_with(self.source.as_str()) {
            *self = Self::new(cx);
        }
        let update = self.stream.update(text, streaming);
        self.source.push_str(&text[self.source.len()..]);
        self.streaming = streaming;
        if !update.settle.is_empty() {
            self.settled_text.push_str(&update.settle);
            let settled_text = &self.settled_text;
            self.settled
                .update(cx, |state, cx| state.set_text(settled_text, cx));
        }
        self.tail_text = update.tail;
        if !streaming && source::needs_document(text) && self.fresh.is_none() {
            let whole = self.settled_text.clone();
            self.fresh = Some(cx.new(|cx| TextViewState::markdown(&whole, cx)));
        }
    }

    /// The views to draw this frame.
    pub(super) fn views(&mut self, cx: &mut App) -> Views {
        if let Some(fresh) = &self.fresh
            && fresh.read(cx).rendered_text().source() == self.settled_text
        {
            self.settled = fresh.clone();
            self.fresh = None;
        }
        let committed = self.settled.read(cx).rendered_text().source().len();
        let pending = if self.drawn {
            self.settled_text.get(committed..).unwrap_or_default()
        } else {
            ""
        };
        let tail = format!("{pending}{}", self.tail_text);
        if tail != self.tail_given {
            let state = self
                .tail
                .get_or_insert_with(|| cx.new(|cx| TextViewState::markdown("", cx)))
                .clone();
            state.update(cx, |state, cx| state.set_text(&tail, cx));
            self.tail_given = tail;
        }
        // A replaced tail still parsing would draw blocks the finished
        // view now holds; it is left out until its parse lands.
        let tail = self.tail.clone().filter(|state| {
            let drawn = state.read(cx).rendered_text();
            let drawn = drawn.source();
            !drawn.is_empty() && self.tail_given.starts_with(drawn)
        });
        let settled = (committed > 0).then(|| self.settled.clone());
        self.drawn |= settled.is_some() || tail.is_some();
        Views {
            settled,
            tail,
            gap: TextViewStyle::default().paragraph_gap(),
        }
    }

    /// The text handed to the views, finished blocks and tail.
    #[cfg(feature = "snapshots")]
    pub(super) fn display(&self) -> String {
        format!("{}{}", self.settled_text, self.tail_text)
    }

    /// Whether both views have parsed everything they were given.
    #[cfg(feature = "snapshots")]
    pub(super) fn current(&self, cx: &App) -> bool {
        let settled = self.settled.read(cx).rendered_text().source() == self.settled_text;
        let tail = self
            .tail
            .as_ref()
            .is_none_or(|tail| tail.read(cx).rendered_text().source() == self.tail_given);
        settled && tail && self.fresh.is_none()
    }

    /// The text the finished blocks' view draws.
    #[cfg(feature = "snapshots")]
    pub(super) fn rendered(&self, cx: &App) -> String {
        self.settled.read(cx).rendered_text().as_str().to_owned()
    }

    /// Whether every block has been handed to the finished blocks' view
    /// and parsed there: the message draws as one text view.
    pub(super) fn whole(&self, cx: &App) -> Option<&str> {
        let done = !self.streaming
            && self.tail_text.is_empty()
            && self.fresh.is_none()
            && self.settled.read(cx).rendered_text().source() == self.settled_text;
        done.then_some(self.settled_text.as_str())
    }
}
