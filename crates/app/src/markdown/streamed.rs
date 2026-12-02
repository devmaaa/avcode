//! The live preview owns one retained view per finished block, so updating
//! a tail neither reparses nor rebuilds the finished blocks' text layouts.
//! Once the message ends a cold whole-part parse replaces the live preview.

mod retained;

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::base::text::{TextView, TextViewState, TextViewStyle};
use gpui_kit::component::v_flex;
use gpui_kit::*;

use super::stream::{Kind, Piece, Stream};
use super::{Look, decorate, literal, spacing};
use retained::{Metrics, Retained};

#[derive(Clone)]
pub(super) struct Presentation {
    pub(super) look: Look,
    pub(super) wrap: Entity<bool>,
    pub(super) root: Option<String>,
}

impl Presentation {
    fn view(&self, state: &Entity<TextViewState>, kind: Kind, cx: &App) -> TextView {
        let mut look = self.look;
        look.kind = kind;
        decorate(
            TextView::new(state),
            look,
            Some(self.wrap.clone()),
            self.root.as_deref(),
            cx,
        )
    }
}

struct BlockView {
    piece: Piece,
    state: Entity<TextViewState>,
    presentation: Presentation,
    metrics: Option<Metrics>,
}

impl BlockView {
    fn new(piece: Piece, presentation: Presentation, cx: &mut App) -> Entity<Self> {
        note_view_parse(cx, piece.display.len());
        let state = cx.new(|cx| TextViewState::markdown(&piece.display, cx));
        cx.new(|_| Self {
            piece,
            state,
            presentation,
            metrics: None,
        })
    }

    fn update(&mut self, piece: Piece, cx: &mut Context<Self>) {
        if self.piece == piece {
            return;
        }
        note_view_parse(cx, piece.display.len());
        self.state
            .update(cx, |state, cx| state.set_text(&piece.display, cx));
        self.piece = piece;
        cx.notify();
    }

    fn retained(entity: &Entity<Self>, metrics: &Metrics, cx: &App) -> AnyElement {
        let block = entity.read(cx);
        let state = block.state.read(cx);
        let size = state.bounds().size;
        if block.metrics.as_ref() == Some(metrics)
            && size.width > Pixels::ZERO
            && state.rendered_text().source().len() == block.piece.display.len()
        {
            Retained {
                block: entity.clone(),
                size,
            }
            .into_any_element()
        } else {
            entity.clone().into_any_element()
        }
    }
}

impl Render for BlockView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.metrics = Some(Metrics::new(window, *self.presentation.wrap.read(cx)));
        #[cfg(feature = "snapshots")]
        super::snapshot_stream::note_layout(cx, self.state.read(cx).rendered_text().source().len());
        self.presentation.view(&self.state, self.piece.kind, cx)
    }
}

pub(super) struct Streamed {
    stream: Stream,
    bytes: usize,
    settled: Vec<(Kind, Entity<BlockView>)>,
    tail: Option<(Kind, Entity<BlockView>)>,
    /// Keep the live preview mounted until this parse is ready to replace it.
    final_view: Option<Final>,
}

struct Final {
    written: String,
    display: SharedString,
    state: Entity<TextViewState>,
    /// Large replies must parse with the view's chart and raw HTML settings
    /// already installed. Mount an empty TextView to give it those settings.
    needs_mount: Rc<Cell<bool>>,
}

impl Final {
    fn new(written: &str, cx: &mut App) -> Self {
        let (display, work) = literal::prepared(written);
        note_stream_parse(cx, work);
        let deferred = display.len() > 4 * 1024;
        let initial = if deferred { "" } else { &display };
        note_view_parse(cx, initial.len());
        Self {
            written: written.to_owned(),
            state: cx.new(|cx| TextViewState::markdown(initial, cx)),
            display: display.into_owned().into(),
            needs_mount: Rc::new(Cell::new(deferred)),
        }
    }

    fn mount(&self, presentation: &Presentation, cx: &App) -> Option<AnyElement> {
        if !self.needs_mount.get() {
            return None;
        }
        let state = self.state.clone();
        let display = self.display.clone();
        let needs_mount = self.needs_mount.clone();
        Some(
            div()
                .absolute()
                .size(px(0.))
                .overflow_hidden()
                .on_children_prepainted(move |_, window, _| {
                    if needs_mount.replace(false) {
                        let state = state.clone();
                        let display = display.clone();
                        window.on_next_frame(move |_, cx| {
                            note_view_parse(cx, display.len());
                            state.update(cx, |state, cx| state.set_text(&display, cx));
                        });
                    }
                })
                .child(presentation.view(&self.state, Kind::Plain, cx))
                .into_any_element(),
        )
    }
}

impl Streamed {
    pub(super) fn new() -> Self {
        Self {
            stream: Stream::default(),
            bytes: 0,
            settled: Vec::new(),
            tail: None,
            final_view: None,
        }
    }

    /// The source grows within a single revision and message part.
    pub(super) fn update(&mut self, text: &str, presentation: &Presentation, cx: &mut App) {
        if !presentation.look.streaming {
            if self
                .final_view
                .as_ref()
                .is_none_or(|view| view.written != text)
            {
                self.final_view = Some(Final::new(text, cx));
            }
            if self.whole(cx).is_some() {
                self.settled.clear();
                self.tail = None;
            }
            return;
        }
        if self.final_view.is_some() || self.bytes > text.len() {
            *self = Self::new();
        }
        if self.bytes == text.len() {
            return;
        }
        self.bytes = text.len();
        let update = self.stream.update(text);
        note_stream_parse(cx, update.parsed);
        self.settled.extend(
            update
                .settled
                .into_iter()
                .map(|piece| (piece.kind, BlockView::new(piece, presentation.clone(), cx))),
        );
        self.tail = update.tail.map(|piece| {
            let kind = piece.kind;
            let view = match self.tail.take() {
                Some((_, view)) => {
                    view.update(cx, |view, cx| view.update(piece, cx));
                    view
                }
                None => BlockView::new(piece, presentation.clone(), cx),
            };
            (kind, view)
        });
    }

    pub(super) fn draw(
        &self,
        presentation: &Presentation,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        if let Some(view) = &self.final_view
            && self.whole(cx).is_some()
        {
            return presentation
                .view(&view.state, Kind::Plain, cx)
                .into_any_element();
        }
        let mut prior = spacing::Prior::default();
        let font = window.text_style().font_size.to_pixels(window.rem_size());
        let gap = TextViewStyle::default()
            .paragraph_gap()
            .to_pixels(window.rem_size());
        let metrics = Metrics::new(window, *presentation.wrap.read(cx));
        v_flex()
            .min_w_0()
            .children(self.settled.iter().map(|(kind, view)| {
                let before = prior.before(*kind, font, gap);
                div()
                    .pt(before)
                    .child(BlockView::retained(view, &metrics, cx))
            }))
            .children(self.tail.iter().map(|(kind, view)| {
                let before = prior.before(*kind, font, gap);
                div().pt(before).child(view.clone())
            }))
            .children(
                self.final_view
                    .as_ref()
                    .and_then(|view| view.mount(presentation, cx)),
            )
            .into_any_element()
    }

    pub(super) fn whole(&self, cx: &App) -> Option<&str> {
        let view = self.final_view.as_ref()?;
        (view.state.read(cx).rendered_text().source().len() == view.display.len())
            .then_some(view.display.as_str())
    }

    #[cfg(feature = "snapshots")]
    pub(super) fn display(&self, cx: &App) -> String {
        if let Some(view) = &self.final_view {
            return view.display.to_string();
        }
        self.settled
            .iter()
            .chain(&self.tail)
            .map(|(_, view)| view.read(cx).piece.display.as_str())
            .collect()
    }

    #[cfg(feature = "snapshots")]
    pub(super) fn current(&self, cx: &App) -> bool {
        if self.final_view.is_some() {
            return self.whole(cx).is_some();
        }
        self.settled.iter().chain(&self.tail).all(|(_, view)| {
            let view = view.read(cx);
            view.state.read(cx).rendered_text().source() == view.piece.display
        })
    }

    #[cfg(feature = "snapshots")]
    pub(super) fn rendered(&self, cx: &App) -> String {
        self.final_view
            .as_ref()
            .map(|view| view.state.read(cx).rendered_text().as_str().to_owned())
            .unwrap_or_default()
    }
}

// The counters are only collected in the off-screen work regression.
fn note_stream_parse(_cx: &App, _bytes: usize) {
    #[cfg(feature = "snapshots")]
    super::snapshot_stream::note_stream_parse(_cx, _bytes);
}

fn note_view_parse(_cx: &App, _bytes: usize) {
    #[cfg(feature = "snapshots")]
    super::snapshot_stream::note_view_parse(_cx, _bytes);
}
