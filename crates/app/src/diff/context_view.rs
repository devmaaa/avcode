//! A bounded reader for unchanged lines outside the inline preview.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::diff::{Diff, DiffHunkSeparator};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::*;

use crate::theme;

use super::presentation::{Card, ContextPage, Ready};

pub(crate) fn render(index: usize, card: &Entity<Card>, ready: &Ready, cx: &App) -> Option<Div> {
    let ranges = ready.prepared.gaps.len();
    if ranges == 0 {
        return None;
    }
    let card = card.downgrade();
    let panel = v_flex().border_t_1().border_color(cx.theme().border);
    Some(match &ready.context {
        None => panel.px(theme::GAP).child(control(
            ("diff-context-open", index),
            "Browse unchanged lines",
            Some((0, 0)),
            &card,
        )),
        Some(page) => panel.child(toolbar(index, &card, ready, page, cx)).child(
            Diff::new(&page.state)
                .header_visible(false)
                .hunk_separator(DiffHunkSeparator::Simple)
                .h((theme::MONO_LINE * page.rows.min(8) as f32 + theme::EDGE).max(px(56.))),
        ),
    })
}

fn toolbar(
    index: usize,
    card: &WeakEntity<Card>,
    ready: &Ready,
    page: &ContextPage,
    cx: &App,
) -> Div {
    let ranges = ready.prepared.gaps.len();
    let pages = ready.prepared.gaps[page.range].pages();
    let previous_range = page.range.checked_sub(1).map(|range| (range, 0));
    let next_range = (page.range + 1 < ranges).then_some((page.range + 1, 0));
    let previous_page = page
        .page
        .checked_sub(1)
        .map(|page_ix| (page.range, page_ix));
    let next_page = (page.page + 1 < pages).then_some((page.range, page.page + 1));
    v_flex()
        .px(theme::GAP)
        .py(theme::INSET)
        .child(
            h_flex()
                .justify_between()
                .child(
                    div()
                        .text_size(theme::SMALL)
                        .text_color(cx.theme().muted_foreground)
                        .child(format!(
                            "{} · Range {} of {ranges}",
                            page.caption,
                            page.range + 1
                        )),
                )
                .child(control(("diff-context-close", index), "Close", None, card)),
        )
        .child(
            h_flex()
                .gap(theme::INSET)
                .flex_wrap()
                .child(
                    control(
                        ("diff-context-previous-range", index),
                        "Previous range",
                        previous_range,
                        card,
                    )
                    .disabled(previous_range.is_none()),
                )
                .child(
                    control(
                        ("diff-context-next-range", index),
                        "Next range",
                        next_range,
                        card,
                    )
                    .disabled(next_range.is_none()),
                )
                .child(
                    control(
                        ("diff-context-previous-page", index),
                        "Previous lines",
                        previous_page,
                        card,
                    )
                    .disabled(previous_page.is_none()),
                )
                .child(
                    control(
                        ("diff-context-next-page", index),
                        "Next lines",
                        next_page,
                        card,
                    )
                    .disabled(next_page.is_none()),
                ),
        )
}

fn control(
    id: (&'static str, usize),
    label: &'static str,
    target: Option<(usize, usize)>,
    card: &WeakEntity<Card>,
) -> Button {
    let card = card.clone();
    Button::new(id)
        .ghost()
        .small()
        .self_start()
        .label(label)
        .on_click(move |_, _, cx| {
            let _ = card.update(cx, |card, cx| {
                if let Some(ready) = &mut card.ready {
                    ready.set_context(target, cx);
                    cx.notify();
                }
            });
        })
}
