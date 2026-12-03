//! The caption and Copy all control for the versioned review text.

use gpui_kit::component::button::Button;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::composer::deck::fit::Fit;
use crate::composer::reviewed_value;
use crate::permission::ReviewDetails;
use crate::permission::scroll::OpenReview;
use crate::permission::selection::{COPY_LIMIT, Source};
use crate::permission::value::{Marked, ValueLine};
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
    // The exact spelling of the review and of every value on the card, in
    // place of the drawn form, on request.
    let needs_exact =
        scroll.source(details).needs_exact() || details.lines().any(|line| line.exact().is_some());
    let exact = needs_exact.then(|| {
        let shown = scroll.exact();
        let (label, spoken) = if shown {
            (
                "Drawn",
                "Showing the exact spelling. Show the request as drawn",
            )
        } else {
            ("Exact", "Show the exact spelling of the request")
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

/// The notes under the review, each true for what the rows above it show:
/// marks that resemble another character, letters marked for their
/// script, and letters not in composed form, counted over the review's
/// text and every line the card draws outside it (`ReviewDetails::lines`),
/// as they reach the screen. With the exact spelling shown, one note says
/// so instead.
pub(super) fn notes(
    source: &Source,
    details: &ReviewDetails,
    form: Fit,
    scroll: &OpenReview,
    cx: &App,
) -> Option<Div> {
    let rows = scroll.row_count();
    let large = form != Fit::Line && rows > 12;
    let exact = scroll.exact();
    let escaped = form != Fit::Line && !exact && source.escaped();
    let mut marked = Marked::default();
    if !exact {
        for section in source.sections() {
            marked.add(&Marked::of(&section.notes, &section.plan));
        }
        for line in details.lines() {
            marked.add(reviewed_value::on_screen(line, cx).marked());
        }
    }
    let marks = marked.notes();
    let rtl = !exact && source.note_sections().any(|notes| notes.right_to_left);
    let limited = scroll.selection.borrow().copy_limited;
    (large || exact || escaped || limited || !marks.is_empty() || rtl).then(|| {
        v_flex()
            .when(large, |note| {
                let line = ValueLine::new()
                    .number(rows)
                    .words(" rows · ")
                    .number(source.len())
                    .words(" bytes");
                note.child(review_note("permission-review-size".into(), &line, cx))
            })
            .when(exact, |note| {
                note.child(
                    target::detail_line(
                        "Exact spelling: printable ASCII stands for itself; every other character is its code point.",
                        cx,
                    )
                    .id("permission-review-exact-note")
                    .test_support()
                    .role(Role::Note),
                )
            })
            .when(escaped, |note| {
                note.child(target::detail_line(
                    "Boxed code points expose invisible characters or unavailable glyphs.",
                    cx,
                ))
            })
            .when(rtl, |note| {
                note.child(
                    target::detail_line("Right-to-left letters are shown in source order.", cx)
                        .id("permission-review-direction")
                        .test_support()
                        .role(Role::Note)
                        .aria_label("Right-to-left letters are shown in source order."),
                )
            })
            .children(marks.iter().map(|(kind, line)| {
                review_note(format!("permission-review-{kind}").into(), line, cx)
            }))
            .when(limited, |note| {
                note.child(target::detail_line(COPY_LIMIT, cx))
            })
    })
}

fn review_note(id: SharedString, line: &ValueLine, cx: &App) -> impl IntoElement {
    target::caption_value(line, cx)
        .px(crate::theme::scale::request_card::WELL_FOOT_LEFT)
        .id(id)
        .test_support()
        .role(Role::Note)
        .aria_label(SharedString::from(line.text().to_owned()))
}
