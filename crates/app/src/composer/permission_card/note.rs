//! The caption directly above the Deck's permission choices.

use gpui_kit::*;
use std::borrow::Cow;

use crate::composer::deck::fit::Fit;
use crate::permission::allow_rule::{Blocked, Presented, Shown};
use crate::permission::subject::Review;
use crate::theme::scale::{request_card, space};

use super::target;

pub(super) fn render(
    review: &Review,
    (form, launch): (Fit, bool),
    blocked: Option<Blocked>,
    presented: Option<Presented>,
    scroll_pending: bool,
    cx: &App,
) -> impl IntoElement {
    let inset = request_card::TOP_X + if launch { space::XS } else { px(0.) };
    let summary = summary(review);
    let waiting = review.blocked_as(Shown::Whole).unwrap_or(match form {
        Fit::Line => Blocked::Shortened,
        Fit::Full | Fit::Whole => Blocked::Offscreen,
    });
    let changed = presented.is_some_and(Presented::changed);
    let (id, text) = match blocked {
        Some(why) => (
            if changed {
                "permission-changed"
            } else {
                "permission-withheld"
            },
            wording(why, changed, scroll_pending),
        ),
        None => ("permission-grant-summary", Cow::Borrowed(summary.as_ref())),
    };
    // The alternatives occupy the same grid cell. They determine its height
    // at the current width, without painting or exposing duplicate text.
    let reserve = wording(waiting, changed, true);
    let settling = wording(Blocked::Settling, changed, false);
    let line = |words: &str| {
        target::caption_line(words.to_owned(), cx)
            .col_start(1)
            .row_start(1)
            .self_end()
            .w_full()
    };
    div()
        .id("deck-permission-note")
        .test_support()
        .pl(inset)
        .pr(inset + space::XS)
        .grid()
        .grid_cols(1)
        .grid_rows_max_content(1)
        .children(
            [reserve.as_ref(), settling.as_ref(), summary.as_ref()]
                .into_iter()
                .filter(|words| *words != text)
                .map(|words| line(words).invisible()),
        )
        .child(
            line(&text)
                .id(id)
                .test_support()
                .role(Role::Note)
                .aria_label(text.into_owned()),
        )
}

fn summary(review: &Review) -> Cow<'static, str> {
    const GRANT: &str = "Allow in thread covers the rule shown above";
    if review.details.scope.is_none() {
        return Cow::Borrowed("Full input shown.");
    }
    let count = review.other_waiting;
    match count {
        0 => Cow::Borrowed(GRANT),
        1 => Cow::Owned(format!("{GRANT} · also answers 1 other waiting request")),
        _ => Cow::Owned(format!(
            "{GRANT} · also answers {count} other waiting requests"
        )),
    }
}

fn wording(why: Blocked, changed: bool, scroll_pending: bool) -> Cow<'static, str> {
    let reason = target::reason(why, scroll_pending);
    if changed && why != Blocked::Changed {
        Cow::Owned(format!("This request changed. {reason}"))
    } else {
        Cow::Borrowed(reason)
    }
}
