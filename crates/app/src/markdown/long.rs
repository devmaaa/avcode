//! Draws a message longer than one part: the part on screen, the way to the
//! others, and the find result's part.

use std::borrow::Cow;

use gpui_kit::component::button::Button;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex};
use gpui_kit::*;

use super::parts::Parts;
use crate::surface::texture_button::{Dress, Scale, Tone, adopt_dressed};
use crate::theme::scale::{dock, radius, space, typography};

/// The part on screen and the find result it was last moved to.
#[derive(Default)]
struct At {
    index: usize,
    /// The person (or Find) chose the part; until then a reply still
    /// streaming shows its newest part.
    chosen: bool,
    /// The find result last moved to: its part, ordinal there and query.
    hit: Option<(usize, usize, String)>,
}

pub(super) struct Shown<'a> {
    pub(super) index: usize,
    pub(super) last: bool,
    /// The part's Markdown, with the fence it starts inside of.
    pub(super) text: Cow<'a, str>,
    /// The find result as an occurrence of the part's own text.
    pub(super) hit: Option<usize>,
    pub(super) footer: AnyElement,
}

/// The part of `text` to draw, kept per message while it is on screen.
/// A new `revision` (the text was replaced, not extended) starts the parts
/// and the part shown over.
pub(super) fn shown<'a>(
    text: &'a str,
    opening: &'a str,
    hit: Option<super::Hit<'_>>,
    (revision, streaming): (usize, bool),
    window: &mut Window,
    cx: &mut App,
) -> Option<Shown<'a>> {
    let parts = window.use_keyed_state(("message-parts", revision), cx, |_, _| Parts::default());
    parts.update(cx, |parts, _| parts.extend(text));
    if parts.read(cx).count() == 1 {
        return None;
    }
    let at = window.use_keyed_state(("message-part", revision), cx, |_, _| At::default());
    // Find names the part its result is drawn in: move there once per
    // result, and leave the person free to move away from it.
    if let Some(hit) = hit
        && at
            .read(cx)
            .hit
            .as_ref()
            .is_none_or(|(part, ordinal, query)| {
                (*part, *ordinal, query.as_str()) != (hit.part, hit.ordinal, hit.query)
            })
    {
        at.update(cx, |at, _| {
            at.index = hit.part;
            at.chosen = true;
            at.hit = Some((hit.part, hit.ordinal, hit.query.to_owned()));
        });
    } else if hit.is_none() && at.read(cx).hit.is_some() {
        at.update(cx, |at, _| at.hit = None);
    }
    // A reply still streaming follows its newest part until the person
    // chooses one, and stays there when it ends.
    let last = parts.read(cx).part(text, usize::MAX).index;
    if streaming && !at.read(cx).chosen && at.read(cx).index != last {
        at.update(cx, |at, _| at.index = last);
    }
    let parts = parts.read(cx);
    let (index, part_hit) = {
        let at = at.read(cx);
        let part_hit = at
            .hit
            .as_ref()
            .filter(|(part, _, _)| *part == at.index)
            .map(|(_, ordinal, _)| *ordinal);
        (at.index, part_hit)
    };
    let part = parts.part(text, index);
    let opening = if part.index == 0 {
        opening
    } else {
        part.opening
    };
    let text = if opening.is_empty() {
        Cow::Borrowed(part.text)
    } else {
        Cow::Owned(format!("{opening}{}", part.text))
    };
    Some(Shown {
        index: part.index,
        last: part.index == last,
        text,
        hit: part_hit,
        footer: footer(part.index, part.count, &at, cx),
    })
}

fn footer(index: usize, count: usize, at: &Entity<At>, cx: &App) -> AnyElement {
    let step = |id: &'static str, label: &'static str, target: usize, enabled: bool| {
        let at = at.clone();
        let button = Button::new(id)
            .small()
            .label(label)
            .on_click(move |_, window, cx| {
                at.update(cx, |at, cx| {
                    at.index = target;
                    at.chosen = true;
                    cx.notify();
                });
                window.refresh();
            });
        let dress = Dress::new(Tone::Ghost, Scale::Small).dimmed(!enabled, dock::DISABLED);
        adopt_dressed(id, button, dress, radius::SM, cx)
    };
    let last = count.saturating_sub(1);
    h_flex()
        .id(SharedString::from(format!(
            "message-part-{}-of-{count}",
            index + 1
        )))
        .test_support()
        .flex_wrap()
        .items_center()
        .gap(space::XS)
        .text_size(typography::SMALL.size)
        .text_color(cx.theme().muted_foreground)
        .child(format!("Part {} of {count} of a long message.", index + 1))
        .child(step("first-part", "First", 0, index > 0))
        .child(step(
            "earlier-part",
            "Earlier",
            index.saturating_sub(1),
            index > 0,
        ))
        .child(step(
            "later-part",
            "Later",
            (index + 1).min(last),
            index < last,
        ))
        .child(step("last-part", "Last", last, index < last))
        .child("Copy message for the full text.")
        .into_any_element()
}
