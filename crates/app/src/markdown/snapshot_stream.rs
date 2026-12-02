//! A reply drawn by the streaming views, kept by the caller, and the same
//! text drawn whole by one cold text view, for the off-screen checks.

use gpui_kit::base::text::{TextView, TextViewState};
use gpui_kit::*;

use super::{Look, Streamed, decorate};

pub(crate) struct Probe {
    streamed: Entity<Streamed>,
    wrap: Entity<bool>,
}

pub(crate) fn probe(cx: &mut App) -> Probe {
    Probe {
        streamed: cx.new(|cx| Streamed::new(cx)),
        wrap: cx.new(|_| true),
    }
}

const LOOK: Look = Look {
    streaming: true,
    copy_code: true,
    prose: true,
};

impl Probe {
    pub(crate) fn update(&self, text: &str, streaming: bool, cx: &mut App) {
        self.streamed
            .update(cx, |streamed, cx| streamed.update(text, streaming, cx));
    }

    /// The text handed to the views, finished blocks and tail.
    pub(crate) fn display(&self, cx: &App) -> String {
        self.streamed.read(cx).display()
    }

    pub(crate) fn draw(&self, cx: &mut App) -> AnyElement {
        super::draw(&self.streamed, LOOK, self.wrap.clone(), None, cx)
    }

    /// Whether both views have parsed everything they were given.
    pub(crate) fn current(&self, cx: &App) -> bool {
        self.streamed.read(cx).current(cx)
    }

    /// The text the finished blocks' view draws.
    pub(crate) fn rendered(&self, cx: &App) -> String {
        self.streamed.read(cx).rendered(cx)
    }

    /// One text view of `display`, parsed whole.
    pub(crate) fn cold(&self, state: &Entity<TextViewState>, cx: &App) -> TextView {
        decorate(
            TextView::new(state),
            LOOK,
            Some(self.wrap.clone()),
            None,
            cx,
        )
    }
}
