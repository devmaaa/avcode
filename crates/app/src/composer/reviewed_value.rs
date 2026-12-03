//! The one way an exact value the person approves or answers with is drawn
//! outside the row review: its review spelling with look-alikes underlined
//! and markers in a style plain text never has (`permission::value::ValueLine`
//! decides all three).

use std::ops::Range;

use gpui_kit::base::TestTextExt as _;
use gpui_kit::*;

use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::Button;

use crate::permission::value::ValueLine;
use crate::surface::texture_button::{self, Tone};
use crate::theme::scale::{radius, space};
use crate::theme::tokens::Palette;

pub(crate) fn text(line: &ValueLine, cx: &App) -> impl IntoElement {
    #[cfg(feature = "snapshots")]
    DRAWN.with_borrow_mut(|drawn| {
        if let Some(drawn) = drawn {
            drawn.push((line.text.clone(), line.marks.len(), line.markers.len()));
        }
    });
    let palette = Palette::of(cx);
    let underline = UnderlineStyle {
        thickness: px(1.),
        color: None,
        wavy: false,
    };
    let styles = spans(line).into_iter().map(|(range, marked, marker)| {
        let mut style = HighlightStyle::default();
        if marked {
            style.underline = Some(underline);
        }
        if marker {
            style.color = Some(palette.text.muted.into());
            style.background_color = Some(palette.control.active.into());
        }
        (range, style)
    });
    StyledText::new(line.text.clone())
        .with_highlights(styles.collect::<Vec<_>>())
        .test_text(line.text.clone())
}

/// Several exact values, each its own bordered element, so that no
/// separator a value could itself contain joins them. `key` names the row,
/// so each value keeps its own exact-spelling state.
pub(crate) fn list(key: &str, lines: &[ValueLine], cx: &App) -> Div {
    let palette = Palette::of(cx);
    component::h_flex()
        .flex_wrap()
        .gap(space::XS)
        .children(lines.iter().enumerate().map(|(index, line)| {
            div()
                .min_w_0()
                .px(space::XS)
                .rounded(radius::SM)
                .border_1()
                .border_color(palette.surface.edge)
                .child(Exact::new(format!("{key}-{index}"), line.clone()))
        }))
}

/// A reviewed value with a small control that shows its exact spelling in
/// place (`permission::exact`), by pointer and by keyboard. The control is
/// only there when the drawn form can hide something; it adds no line, and
/// its state is this value's own and is said in words, not colour.
#[derive(IntoElement)]
pub(crate) struct Exact {
    key: SharedString,
    line: ValueLine,
}

impl Exact {
    /// `key` is unique on the window: the control's element id is
    /// `{key}-exact`.
    pub(crate) fn new(key: impl Into<SharedString>, line: ValueLine) -> Self {
        Self {
            key: key.into(),
            line,
        }
    }
}

impl RenderOnce for Exact {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Some(exact) = self.line.exact_line() else {
            return text(&self.line, cx).into_any_element();
        };
        let open = window.use_keyed_state(
            SharedString::from(format!("{}-exact-state", self.key)),
            cx,
            |_, _| false,
        );
        let shown = *open.read(cx);
        let (line, label, spoken) = if shown {
            (
                exact,
                "Drawn",
                "Showing the exact spelling. Show the value as drawn",
            )
        } else {
            (self.line, "Exact", "Show the exact spelling")
        };
        let id = SharedString::from(format!("{}-exact", self.key));
        let button = Button::new(id.clone())
            .xsmall()
            .label(label)
            .accessibility_label(spoken)
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                open.update(cx, |open, cx| {
                    *open = !*open;
                    cx.notify();
                });
            });
        let button = texture_button::adopt(id, button, Tone::Ghost, radius::SM, cx);
        component::h_flex()
            .min_w_0()
            .gap(space::XS)
            .child(div().min_w_0().child(text(&line, cx)))
            .child(button)
            .into_any_element()
    }
}

/// Ordered, non-overlapping spans with whether each is marked and whether
/// it is a marker.
fn spans(line: &ValueLine) -> Vec<(Range<usize>, bool, bool)> {
    let mut cuts: Vec<usize> = line
        .marks
        .iter()
        .chain(&line.markers)
        .flat_map(|range| [range.start, range.end])
        .collect();
    cuts.sort_unstable();
    cuts.dedup();
    let within = |ranges: &[Range<usize>], at: usize| {
        ranges
            .iter()
            .any(|range| range.start <= at && at < range.end)
    };
    let mut spans: Vec<(Range<usize>, bool, bool)> = Vec::new();
    for pair in cuts.windows(2) {
        let (start, end) = (pair[0], pair[1]);
        let marked = within(&line.marks, start);
        let marker = within(&line.markers, start);
        if !(marked || marker) {
            continue;
        }
        match spans.last_mut() {
            Some((range, was_marked, was_marker))
                if range.end == start && *was_marked == marked && *was_marker == marker =>
            {
                range.end = end;
            }
            _ => spans.push((start..end, marked, marker)),
        }
    }
    spans
}

#[cfg(feature = "snapshots")]
thread_local! {
    static DRAWN: std::cell::RefCell<Option<Vec<(String, usize, usize)>>> =
        const { std::cell::RefCell::new(None) };
}

/// Start recording each drawn value line with its underlined span count
/// and its marker count.
#[cfg(feature = "snapshots")]
pub(crate) fn record() {
    DRAWN.with_borrow_mut(|drawn| *drawn = Some(Vec::new()));
}

#[cfg(feature = "snapshots")]
pub(crate) fn take() -> Vec<(String, usize, usize)> {
    DRAWN.with_borrow_mut(Option::take).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::spans;
    use crate::permission::value::ValueLine;

    #[test]
    fn marks_and_markers_become_separate_ordered_spans() {
        let line = ValueLine::of("\u{430}\u{200b}x");
        assert_eq!(line.text, "\u{430}⟨U+200B⟩x");
        assert_eq!(spans(&line), [(0..2, true, false), (2..14, false, true)]);
    }
}
