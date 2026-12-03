//! Drives the same Markdown views off screen and counts the bytes at the
//! stream parser, TextView input and layout entry points.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;

use gpui_kit::base::text::{TextView, TextViewState};
use gpui_kit::*;

use super::{Kind, Look, Presentation, Streamed, decorate};

pub(crate) struct Probe {
    streamed: Entity<Streamed>,
    wrap: Entity<bool>,
    streaming: bool,
}

pub(crate) fn probe(cx: &mut App) -> Probe {
    Probe {
        streamed: cx.new(|_| Streamed::new()),
        wrap: cx.new(|_| true),
        streaming: true,
    }
}

fn look(streaming: bool) -> Look {
    Look {
        streaming,
        copy_code: true,
        prose: true,
        kind: Kind::Plain,
    }
}

impl Probe {
    pub(crate) fn revise(&self, revision: usize, cx: &mut App) {
        self.streamed
            .update(cx, |streamed, cx| streamed.revision(revision, cx));
    }

    pub(crate) fn update(&mut self, text: &str, streaming: bool, cx: &mut App) {
        self.streaming = streaming;
        let presentation = self.presentation();
        self.streamed.update(cx, |streamed, cx| {
            streamed.update(text, &presentation, cx);
        });
    }

    fn presentation(&self) -> Presentation {
        Presentation {
            look: look(self.streaming),
            wrap: self.wrap.clone(),
            root: Some("/".to_owned()),
        }
    }

    pub(crate) fn display(&self, cx: &App) -> String {
        self.streamed.read(cx).display(cx)
    }

    pub(crate) fn draw(&self, window: &Window, cx: &App) -> AnyElement {
        self.streamed
            .read(cx)
            .draw(&self.presentation(), window, cx)
    }

    pub(crate) fn current(&self, cx: &App) -> bool {
        self.streamed.read(cx).current(cx)
    }

    pub(crate) fn final_is_visible(&self, cx: &App) -> bool {
        self.streamed.read(cx).whole(cx).is_some()
    }

    pub(crate) fn rendered(&self, cx: &App) -> String {
        self.streamed.read(cx).rendered(cx)
    }

    /// One text view, after applying the same raw HTML guard as production.
    pub(crate) fn cold(&self, state: &Entity<TextViewState>, cx: &App) -> TextView {
        decorate(
            TextView::new(state),
            look(self.streaming),
            Some(self.wrap.clone()),
            Some("/"),
            cx,
        )
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Work {
    pub(crate) stream_parse: usize,
    pub(crate) view_input: usize,
    pub(crate) layout: usize,
    pub(crate) layouts: usize,
}

#[derive(Default)]
struct Observed {
    work: Cell<Work>,
    links: RefCell<BTreeSet<String>>,
}

impl Global for Observed {}

pub(crate) fn start(cx: &mut App) {
    cx.set_global(Observed::default());
}

pub(crate) fn work(cx: &App) -> Work {
    cx.global::<Observed>().work.get()
}

pub(crate) fn links(cx: &App) -> BTreeSet<String> {
    cx.global::<Observed>().links.borrow().clone()
}

fn add(cx: &App, bytes: usize, field: impl FnOnce(&mut Work) -> &mut usize) {
    if let Some(observed) = cx.try_global::<Observed>() {
        let mut work = observed.work.get();
        *field(&mut work) += bytes;
        observed.work.set(work);
    }
}

pub(super) fn note_stream_parse(cx: &App, bytes: usize) {
    add(cx, bytes, |work| &mut work.stream_parse);
}

pub(super) fn note_view_parse(cx: &App, bytes: usize) {
    add(cx, bytes, |work| &mut work.view_input);
}

pub(super) fn note_layout(cx: &App, bytes: usize) {
    add(cx, bytes, |work| &mut work.layout);
    add(cx, 1, |work| &mut work.layouts);
}

pub(super) fn note_link(cx: &App, url: &str) {
    if let Some(observed) = cx.try_global::<Observed>() {
        observed.links.borrow_mut().insert(url.to_owned());
    }
}

impl Probe {
    pub(crate) fn select_preview(&self, cx: &mut App) {
        self.streamed
            .update(cx, |streamed, cx| streamed.select_preview(cx));
    }

    pub(crate) fn selected(&self, cx: &App) -> String {
        self.streamed.read(cx).selected(cx)
    }

    pub(crate) fn clear_preview_selection(&self, cx: &mut App) {
        self.streamed
            .update(cx, |streamed, cx| streamed.clear_preview_selection(cx));
    }
}
