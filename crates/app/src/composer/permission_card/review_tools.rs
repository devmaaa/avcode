//! The caption and Copy all control for the versioned review text.

use gpui_kit::component::button::Button;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::composer::deck::fit::Fit;
use crate::permission::ReviewDetails;
use crate::permission::scroll::OpenReview;
use crate::permission::selection::{COPY_LIMIT, Source};
use crate::surface::texture_button::{self, Tone};
use crate::theme::scale::{radius, space};

use super::target;

pub(super) fn controls(
    toggle: Option<AnyElement>,
    details: &ReviewDetails,
    form: Fit,
    scroll: &OpenReview,
    cx: &App,
) -> Option<AnyElement> {
    if form == Fit::Line || details.withheld.is_some() {
        return toggle;
    }
    let copy = scroll.clone();
    // Copy takes the reviewed text's original bytes. Values drawn on their
    // own lines (a model, a folder, a grant) are not in it: say so.
    let (label, spoken) = if details.identity.is_some() {
        (
            "Copy input",
            "Copy the permission input. Separate tool, model, folder and grant lines are outside the copied input.",
        )
    } else if details.value_lines().next().is_some() {
        (
            "Copy input",
            "Copy the permission input; the model, folder and grant lines are not included",
        )
    } else {
        ("Copy all", "Copy all permission input")
    };
    let button = Button::new("permission-copy-all")
        .xsmall()
        .label(label)
        .accessibility_label(spoken)
        .on_click(move |_, window, cx| {
            copy.copy(true, window, cx);
        });
    let button = texture_button::adopt("permission-copy-all", button, Tone::Ghost, radius::SM, cx);
    // The exact spelling, in place of the drawn review, on request.
    let exact = scroll.source(details).needs_exact().then(|| {
        let shown = scroll.exact();
        let (label, spoken) = if shown {
            (
                "Drawn",
                "Showing the exact spelling. Show the review as drawn",
            )
        } else {
            ("Exact", "Show the exact spelling of the review")
        };
        let toggle = scroll.clone();
        let button = Button::new("permission-exact")
            .xsmall()
            .label(label)
            .accessibility_label(spoken)
            .on_click(move |_, window, _| {
                toggle.toggle_exact();
                window.refresh();
            });
        texture_button::adopt("permission-exact", button, Tone::Ghost, radius::SM, cx)
    });
    Some(
        h_flex()
            .flex_none()
            .gap(space::XS)
            .children(toggle)
            .children(exact)
            .child(button)
            .into_any_element(),
    )
}

/// The notes under the review. Marks count the review's text and every
/// exact value the card draws outside it (`ReviewDetails::value_lines`).
pub(super) fn notes(
    source: &Source,
    details: &ReviewDetails,
    form: Fit,
    scroll: &OpenReview,
    cx: &App,
) -> Option<Div> {
    let rows = scroll.row_count();
    let large = form != Fit::Line && rows > 12;
    let escaped = form != Fit::Line && source.escaped();
    let marked: usize = source
        .note_sections()
        .map(|notes| notes.marked_count)
        .chain(details.value_lines().map(|line| line.marked_count))
        .sum();
    let uncomposed: usize = source
        .note_sections()
        .map(|notes| notes.uncomposed)
        .chain(details.value_lines().map(|line| line.uncomposed))
        .sum();
    let rtl = source.note_sections().any(|notes| notes.right_to_left);
    let limited = scroll.selection.borrow().copy_limited;
    (large || escaped || limited || marked > 0 || uncomposed > 0 || rtl).then(|| {
        v_flex()
            .when(large, |note| {
                let count = crate::thread_index::count;
                let label = format!("{} rows · {} bytes", count(rows), count(source.len()));
                note.child(
                    target::detail_line(label.clone(), cx)
                        .id("permission-review-size")
                        .test_support()
                        .role(Role::Note)
                        .aria_label(label),
                )
            })
            .when(escaped, |note| {
                note.child(target::detail_line(
                    "Boxed code points expose invisible characters or unavailable glyphs.",
                    cx,
                ))
            })
            .when(rtl, |note| {
                note.child(review_note(
                    "permission-review-direction",
                    "Right-to-left letters are shown in source order.".into(),
                    cx,
                ))
            })
            .when(marked > 0, |note| {
                note.child(review_note(
                    "permission-review-confusables",
                    crate::permission::value::note(marked, &kinds(source, details)),
                    cx,
                ))
            })
            .when(uncomposed > 0, |note| {
                note.child(review_note(
                    "permission-review-uncomposed",
                    crate::permission::value::uncomposed_note(uncomposed),
                    cx,
                ))
            })
            .when(limited, |note| {
                note.child(target::detail_line(COPY_LIMIT, cx))
            })
    })
}

/// What the marks are, in order of first appearance across the review
/// and the card's exact values.
fn kinds(source: &Source, details: &ReviewDetails) -> Vec<String> {
    let mut kinds: Vec<String> = Vec::new();
    let review = source.note_sections().flat_map(|notes| notes.kinds());
    let values = details
        .value_lines()
        .flat_map(|line| line.kinds.iter().cloned());
    for kind in review.chain(values) {
        if !kinds.contains(&kind) {
            kinds.push(kind);
        }
    }
    kinds
}

fn review_note(id: &'static str, text: String, cx: &App) -> impl IntoElement {
    target::detail_line(text.clone(), cx)
        .id(id)
        .test_support()
        .role(Role::Note)
        .aria_label(text)
}
