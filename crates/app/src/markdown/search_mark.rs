//! Document-wide parsing and the current find result in a mounted message.

use gpui_kit::base::text::{RangeHighlight, TextView, TextViewState};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::*;

use crate::conversation::search::occurrence;

struct Marked {
    state: Entity<TextViewState>,
    text: String,
    painted: Option<(usize, String)>,
}

impl Marked {
    fn new(text: &str, cx: &mut App) -> Self {
        Self {
            state: cx.new(|cx| TextViewState::markdown(text, cx)),
            text: text.to_owned(),
            painted: None,
        }
    }

    fn update(&mut self, text: &str, document: bool, cx: &mut App) {
        self.text = text.to_owned();
        if document {
            // TextView's append path only reparses its tail. References
            // and raw HTML blocks can need the preceding source.
            self.state = cx.new(|cx| TextViewState::markdown(text, cx));
        } else {
            self.state.update(cx, |state, cx| state.set_text(text, cx));
        }
        self.painted = None;
    }
}

pub(super) fn view(
    text: &str,
    hit: Option<(usize, &str)>,
    document: bool,
    window: &mut Window,
    cx: &mut App,
) -> TextView {
    let marked = window.use_keyed_state("parsed-message", cx, |_, cx| Marked::new(text, cx));
    if marked.read(cx).text != text {
        marked.update(cx, |marked, cx| {
            marked.update(text, document, cx);
        });
    }
    let state = marked.read(cx).state.clone();
    if let Some((ordinal, query)) = hit
        && marked
            .read(cx)
            .painted
            .as_ref()
            .is_none_or(|(previous, term)| *previous != ordinal || term != query)
    {
        let rendered = state.read(cx).rendered_text();
        let range = occurrence(text, query, ordinal)
            .and_then(|range| rendered.range_for_source(range))
            .or_else(|| occurrence(rendered.as_str(), query, ordinal));
        if let Some(range) = range {
            let color = cx.theme().selection;
            marked.update(cx, |marked, _| {
                marked.painted = Some((ordinal, query.to_owned()));
            });
            state.update(cx, |state, cx| {
                let _ = state.set_range_highlights([RangeHighlight::new(range.clone(), color)], cx);
                let _ = state.reveal_range(range, cx);
            });
        }
    } else if hit.is_none() && marked.read(cx).painted.is_some() {
        marked.update(cx, |marked, _| marked.painted = None);
        state.update(cx, |state, cx| state.clear_range_highlights(cx));
    }
    TextView::new(&state)
}

#[cfg(feature = "snapshots")]
pub(crate) fn inspect(
    chunks: &[&str],
    cx: &mut App,
) -> (Entity<TextViewState>, Entity<TextViewState>) {
    let mut streamed = Marked::new("", cx);
    let mut text = String::new();
    for chunk in chunks {
        text.push_str(chunk);
        streamed.update(&text, super::source::needs_document(&text), cx);
    }
    let cold = cx.new(|cx| TextViewState::markdown(&text, cx));
    (streamed.state, cold)
}
