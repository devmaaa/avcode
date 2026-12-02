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
    let scroll = scroll.clone();
    let button = Button::new("permission-copy-all")
        .xsmall()
        .label("Copy all")
        .accessibility_label("Copy all permission input")
        .on_click(move |_, window, cx| {
            scroll.copy(true, window, cx);
        });
    let button = texture_button::adopt("permission-copy-all", button, Tone::Ghost, radius::SM, cx);
    Some(
        h_flex()
            .flex_none()
            .gap(space::XS)
            .children(toggle)
            .child(button)
            .into_any_element(),
    )
}

pub(super) fn notes(source: &Source, form: Fit, scroll: &OpenReview, cx: &App) -> Option<Div> {
    let rows = scroll.row_count();
    let large = form != Fit::Line && rows > 12;
    let escaped = form != Fit::Line && source.escaped();
    let marked: usize = source.note_sections().map(|notes| notes.marked_count).sum();
    let rtl = source.note_sections().any(|notes| notes.right_to_left);
    let limited = scroll.selection.borrow().copy_limited;
    (large || escaped || limited || marked > 0 || rtl).then(|| {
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
                let noun = if marked == 1 { "character" } else { "characters" };
                note.child(review_note(
                    "permission-review-confusables",
                    format!(
                        "{} marked {noun} ({}). Underlined characters differ from any Latin letters they resemble.",
                        crate::thread_index::count(marked),
                        scripts(source)
                    ),
                    cx,
                ))
            })
            .when(limited, |note| {
                note.child(target::detail_line(COPY_LIMIT, cx))
            })
    })
}

/// "Cyrillic", "Cyrillic and Greek", "Cyrillic, Greek and symbols".
fn scripts(source: &Source) -> String {
    let mut names: Vec<&str> = Vec::new();
    for name in source.note_sections().flat_map(|notes| notes.scripts()) {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    match names.split_last() {
        Some((last, [])) => (*last).to_owned(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
        None => String::new(),
    }
}

fn review_note(id: &'static str, text: String, cx: &App) -> impl IntoElement {
    target::detail_line(text.clone(), cx)
        .id(id)
        .test_support()
        .role(Role::Note)
        .aria_label(text)
}
