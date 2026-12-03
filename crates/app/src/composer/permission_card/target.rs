//! The exact command, path or host a permission request is about, composed
//! as one block: a sunken well nested in the card with the input, a footer
//! inside the well with the harness's own title and the way to the full
//! input, and the grant's scope and folder under it.
//!
//! The well takes one of three forms (`composer::deck::fit`): all of the
//! input at its natural height, when its wrapped lines fit the card's room;
//! one line of it cut with an ellipsis, when they do not; or the full
//! review the person opened, which may scroll. An expanded review counts
//! as showing all of it once the scroll box exposes its end.

use avcode_events::{PermissionId, ThreadId};
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::button::Button;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::composer::deck::fit::{self, Fit};
use crate::permission::allow_rule::{Blocked, Presented};
use crate::permission::scroll::{OpenReview, ReviewPaint};
use crate::permission::selection::{Section, Source};
use crate::permission::value::ValueLine;
use crate::permission::{LaunchContext, ReviewDetails};
use crate::surface::texture_button::{self, Tone};
use crate::surface::{Edge, EdgeOf as _};
use crate::theme::scale::{column, radius, request_card, space, typography};
use crate::theme::tokens::{Palette, shadow};
use crate::tool_card::contained_scroll;
use crate::view::WorkspaceView;

pub(crate) struct Layout {
    pub(crate) expanded: bool,
    pub(crate) scroll: OpenReview,
    pub(crate) place: Place,
    pub(crate) paint: ReviewPaint,
    /// The well's width after the surrounding card and column insets.
    pub(crate) width: Pixels,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place {
    Deck,
    Native,
    NeedsYou,
}

impl Layout {
    pub(super) fn line_height(&self) -> Pixels {
        if self.place == Place::Deck {
            typography::BODY.line_height
        } else {
            typography::CODE_SMALL.line_height
        }
    }
}

pub(crate) struct Drawn {
    pub(crate) body: Div,
    pub(crate) form: Fit,
    pub(crate) toggle: Option<AnyElement>,
}

impl Drawn {
    pub(super) fn new(
        body: Div,
        form: Fit,
        toggle: Option<AnyElement>,
        layout: Layout,
        room: Pixels,
    ) -> Self {
        let body = v_flex().w_full().child(WellBody {
            body,
            scroll: layout.scroll,
            place: layout.place,
            expanded: layout.expanded,
            room,
            paint: layout.paint,
        });
        Self { body, form, toggle }
    }
}

/// The review's room where the surface does not measure its own: six
/// lines and a half again.
pub(crate) fn default_room() -> Pixels {
    column::target_max() * 1.5
}

/// The review, and whether all of it is on screen: drawn whole at its
/// natural height, or opened in full by the person.
pub(crate) fn review(
    details: &ReviewDetails,
    thread: &ThreadId,
    id: &PermissionId,
    layout: Layout,
    cx: &Context<WorkspaceView>,
) -> Drawn {
    review_in(details, (thread, id), layout, default_room(), cx)
}

/// The review in `room`, and the form it was drawn in.
pub(crate) fn review_in(
    details: &ReviewDetails,
    (thread, id): (&ThreadId, &PermissionId),
    layout: Layout,
    room: Pixels,
    cx: &Context<WorkspaceView>,
) -> Drawn {
    let scroll = layout.scroll.clone();
    let source = scroll.source(details);
    let width = (layout.width - request_card::WELL_X * 2.).max(typography::CODE_SMALL.size);
    let line_height = layout.line_height();
    let form = if layout.expanded {
        Fit::Full
    } else {
        fit::fit(
            content_height(&source, width, line_height, room, cx),
            room,
            false,
        )
    };
    let section = |id, text| match form {
        Fit::Line => one_line(id, text, &layout.paint, cx).into_any_element(),
        Fit::Whole | Fit::Full => block(id, text, &layout, &scroll, cx),
    };
    let body = v_flex()
        .px(request_card::WELL_X)
        .py(request_card::WELL_Y)
        .child(section("permission-details", &source.target))
        .when_some(source.input.as_ref(), |body, input| {
            body.child(input_label(cx))
                .child(section("permission-full-input", input))
        });
    let toggle = (form != Fit::Whole).then(|| toggle((thread, id), layout.expanded, cx));
    let toggle = super::review_tools::controls(toggle, details, form, &scroll, cx);
    let well = v_flex().w_full().child(
        div()
            .id(SharedString::from(format!(
                "permission-well-{thread}-{}",
                id.0
            )))
            .child(body),
    );
    let palette = Palette::of(cx);
    // The card's one Exact control shows every value on it exactly.
    let exact = scroll.exact();
    let review = v_flex()
        .w_full()
        .gap(space::XS)
        .children(details.requester.as_ref().map(|requester| {
            value_line(requester, typography::CAPTION, exact, cx)
                .px(request_card::WELL_FOOT_LEFT)
                .id("permission-requester")
                .test_support()
                .role(Role::Note)
                .aria_label(SharedString::from(requester.text().to_owned()))
        }))
        .children(
            details
                .title
                .as_ref()
                .map(|title| harness_title(title, exact, cx)),
        )
        .children(details.identity.as_ref().map(|line| {
            value_line(line, typography::CAPTION, exact, cx)
                .id("permission-tool-identity")
                .test_support()
                .role(Role::Group)
                .aria_label(SharedString::from(line.text().to_owned()))
        }))
        .children(
            details
                .launch
                .as_ref()
                .map(|context| launch_context(context, exact, cx)),
        )
        .children(details.folder.as_ref().map(|folder| {
            value_line(folder, typography::CAPTION, exact, cx)
                .px(request_card::WELL_FOOT_LEFT)
                .id("permission-grant-folder")
                .test_support()
                .role(Role::Note)
                .aria_label(SharedString::from(folder.text().to_owned()))
        }))
        .children(
            details
                .scope
                .as_ref()
                .map(|scope| grant_scope(scope, exact, cx)),
        )
        .children(super::review_tools::notes(
            &source, details, form, &scroll, cx,
        ))
        .child(
            div()
                .w_full()
                .rounded(request_card::WELL_RADIUS)
                .bg(palette.surface.sunken.background)
                .shadow(shadow::sunken(palette.dark))
                .overflow_hidden()
                .child(well),
        );
    Drawn::new(review, form, toggle, layout, room)
}

/// The height the input takes drawn whole: its wrapped lines at the well's
/// width, the label over the harness's input, and the well's padding.
fn content_height(
    source: &Source,
    width: Pixels,
    line_height: Pixels,
    room: Pixels,
    cx: &App,
) -> Pixels {
    let target = wrapped_height(&source.target.label, width, line_height, room, cx);
    if target > room {
        return target;
    }
    let input = source.input.as_ref().map_or(Pixels::ZERO, |input| {
        wrapped_height(&input.label, width, line_height, room, cx)
            + space::XS
            + typography::SMALL.line_height
    });
    request_card::WELL_Y * 2. + target + input
}

/// For a folded input only the first line beyond the room matters.
pub(super) fn wrapped_height(
    text: &str,
    width: Pixels,
    line_height: Pixels,
    room: Pixels,
    cx: &App,
) -> Pixels {
    let theme = base::Theme::global(cx);
    let mut wrapper = cx.text_system().line_wrapper(
        font(theme.tokens.typography.mono),
        typography::CODE_SMALL.size,
    );
    let limit = (f32::from(room) / f32::from(line_height)) as usize + 1;
    let mut lines = 0;
    for line in text.split('\n') {
        let fragments = [LineFragment::Text { text: line }];
        lines += 1 + wrapper
            .wrap_line(&fragments, width, IndentAdjustment::NoIndent)
            .take(limit - lines - 1)
            .count();
        if lines == limit {
            break;
        }
    }
    line_height * lines as f32
}

/// A part's first line, cut with an ellipsis: the card shows what the
/// request is about, and the line under the well says the rest is not
/// shown. Assistive technology hears all of it.
pub(super) fn one_line(
    id: &'static str,
    section: &Section,
    paint: &ReviewPaint,
    cx: &App,
) -> impl IntoElement {
    paint.cut_text();
    let text = &section.label;
    // Only a prefix can reach the preview. Keep a very long input line out
    // of the text shaper until the person opens its full review.
    const PREVIEW_BYTES: usize = 4096;
    let line = text.lines().next().unwrap_or_default();
    let first = line[..line.floor_char_boundary(PREVIEW_BYTES)].to_owned();
    let label = if first.len() == text.len() {
        text.clone()
    } else {
        SharedString::from(format!(
            "{text}\n(Some characters hidden here; open the full input to see them)"
        ))
    };
    // A cluster without a glyph would draw as a box here: the full review
    // spells it.
    let first = if section.notes.needs_full_review()
        || crate::composer::glyph_coverage::undrawable([first.as_str()], cx) != Default::default()
    {
        "Open the full input to review this text.".to_owned()
    } else {
        first
    };
    div()
        .id(id)
        .test_support()
        .role(Role::Group)
        .aria_label(label)
        .w_full()
        .min_w_0()
        .truncate()
        .font_family(cx.theme().mono_font_family.clone())
        .text_size(typography::CODE_SMALL.size)
        .line_height(typography::CODE_SMALL.line_height)
        .text_color(Palette::of(cx).text.primary)
        .child(first)
}

fn input_label(cx: &App) -> Div {
    div()
        .pt(space::XS)
        .text_size(typography::SMALL.size)
        .line_height(typography::SMALL.line_height)
        .text_color(Palette::of(cx).text.muted)
        .child("Full input from the harness")
}

/// Why Allow takes no input (`allow_rule::Blocked::words`), under the
/// review.
pub(crate) fn blocked_line(words: &'static str, cx: &App) -> impl IntoElement {
    detail_line(words, cx)
        .id("permission-withheld")
        .test_support()
        .role(Role::Note)
        .aria_label(words)
}

pub(crate) fn changed_line(presented: Option<Presented>, cx: &App) -> Option<impl IntoElement> {
    presented.filter(|review| review.changed()).map(|_| {
        detail_line(Blocked::Changed.words(), cx)
            .id("permission-changed")
            .test_support()
            .role(Role::Note)
            .aria_label(Blocked::Changed.words())
    })
}

/// Every part in the code face, whole and wrapped.
pub(super) fn block(
    id: &'static str,
    section: &Section,
    layout: &Layout,
    scroll: &OpenReview,
    cx: &App,
) -> AnyElement {
    div()
        .id(id)
        .w_full()
        .font_family(cx.theme().mono_font_family.clone())
        .text_size(typography::CODE_SMALL.size)
        .line_height(layout.line_height())
        .text_color(Palette::of(cx).text.primary)
        .child(super::rows::Review {
            id,
            section: section.clone(),
            line_height: layout.line_height(),
            paint: layout.paint.clone(),
            scroll: scroll.clone(),
            selection_color: Palette::of(cx).accent.selection,
        })
        .test_support()
        .role(Role::Group)
        .aria_label(section.label.clone())
        .into_any_element()
}

/// The well's body: whole at its natural height, or, opened in full, in a
/// box that scrolls inside the card.
#[derive(IntoElement)]
pub(super) struct WellBody {
    pub(super) body: Div,
    pub(super) scroll: OpenReview,
    pub(super) place: Place,
    pub(super) expanded: bool,
    pub(super) room: Pixels,
    pub(super) paint: ReviewPaint,
}

impl RenderOnce for WellBody {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let area = div().id("permission-review-body");
        if self.place == Place::Deck {
            return area.child(self.body).into_any_element();
        }
        let scroll = self.scroll;
        let keyboard = scroll.clone();
        let area = area
            .track_focus(&scroll.focus(cx))
            .role(Role::Group)
            .aria_label("Permission input")
            .on_key_down(move |event, window, cx| scroll_input(event, &keyboard, window, cx));
        if self.place == Place::Native && !self.expanded {
            return area.child(self.body).into_any_element();
        }
        let handle = scroll.handle.clone();
        let focus = Palette::of(cx).control.selected;
        let cap = self
            .room
            .min(default_room())
            .min(window.viewport_size().height * 0.34);
        let area = area
            .max_h(cap)
            .pr(space::SM)
            .overflow_y_scroll()
            .aria_label("Permission input. Use arrow keys or Page Up and Page Down to scroll. Use End to jump to the end.")
            // Its focus fill meets the well's rounded top.
            .edge_of(Edge::Top, request_card::WELL_RADIUS)
            .focus_visible(move |area| area.bg(focus));
        let scrollbar = crate::surface::vertical_scrollbar(&handle, cx);
        div()
            .relative()
            .on_children_prepainted(move |children, window, cx| {
                if let Some(bounds) = children.first() {
                    scroll.measure(*bounds, &self.paint, window, cx);
                }
            })
            .id("permission-review-scrollbox")
            .test_support()
            .child(contained_scroll::with_handle(area, handle, self.body))
            .child(div().absolute().inset_0().child(scrollbar))
            .into_any_element()
    }
}

pub(crate) fn reason(why: Blocked, scroll_pending: bool) -> &'static str {
    if why == Blocked::Offscreen && scroll_pending {
        "Scroll to the end of the full input before allowing."
    } else {
        why.words()
    }
}

pub(super) fn scroll_input(
    event: &KeyDownEvent,
    scroll: &OpenReview,
    window: &mut Window,
    cx: &mut App,
) {
    let modified = event.keystroke.modifiers;
    if event.keystroke.key == "c"
        && modified.secondary(cx)
        && !modified.alt
        && !modified.shift
        && scroll.copy(false, window, cx)
    {
        cx.stop_propagation();
        return;
    }
    if event.keystroke.modifiers.modified() {
        return;
    }
    let handle = &scroll.handle;
    let delta = match event.keystroke.key.as_str() {
        "up" => typography::CODE.line_height,
        "down" => -typography::CODE.line_height,
        "pageup" => handle.bounds().size.height,
        "pagedown" => -handle.bounds().size.height,
        "home" => handle.max_offset().y,
        "end" => -handle.max_offset().y,
        _ => return,
    };
    let before = handle.offset();
    let y = (before.y + delta).max(-handle.max_offset().y).min(px(0.));
    if y != before.y {
        handle.set_offset(point(before.x, y));
        window.refresh();
        cx.stop_propagation();
    }
}

/// Pinned outside the scroll viewport, so the review can be folded from anywhere.
fn toggle(
    (thread, id): (&ThreadId, &PermissionId),
    expanded: bool,
    cx: &Context<WorkspaceView>,
) -> AnyElement {
    let (thread, id) = (thread.clone(), id.clone());
    let button = Button::new("permission-expand-target")
        .xsmall()
        .flex_none()
        .aria_expanded(expanded)
        .label(if expanded {
            "Show less"
        } else {
            "Show full input"
        })
        .on_click(cx.listener(move |view, _, _, cx| {
            view.toggle_permission_target(&thread, &id, cx);
        }));
    texture_button::adopt(
        "permission-expand-target",
        button,
        Tone::Ghost,
        radius::SM,
        cx,
    )
    .into_any_element()
}

/// The harness's own title for the call: a reviewed value.
pub(crate) fn harness_title(title: &ValueLine, exact: bool, cx: &App) -> impl IntoElement {
    let line = ValueLine::new().words("Harness title · ").then(title);
    let label = SharedString::from(line.text().to_owned());
    let palette = Palette::of(cx);
    div()
        .min_w_0()
        .w_full()
        .text_size(typography::STAMP.size)
        .line_height(typography::STAMP.line_height)
        .text_color(palette.text.muted)
        .child(crate::composer::reviewed_value::line(&line, exact, cx))
        .id("permission-harness-title")
        .test_support()
        .role(Role::Group)
        .aria_label(label)
}

/// A muted line of avcode's own words. It takes only static text, so no
/// value from a harness can reach the card through it: such a value is a
/// `ValueLine`, drawn by `value_line` or `caption_value`.
pub(super) fn detail_line(text: &'static str, cx: &App) -> Div {
    caption_line(text, cx).px(request_card::WELL_FOOT_LEFT)
}

pub(super) fn caption_line(text: &'static str, cx: &App) -> Div {
    div()
        .min_w_0()
        .text_size(typography::CAPTION.size)
        .line_height(typography::CAPTION.line_height)
        .text_color(Palette::of(cx).text.muted)
        .child(text.test_text(text))
}

/// A caption made of avcode's words and counts (`ValueLine`).
pub(super) fn caption_value(line: &ValueLine, cx: &App) -> Div {
    value_line(line, typography::CAPTION, false, cx)
}

/// A muted line with exact values, drawn by `reviewed_value::line`; with
/// `exact` set, in its exact spelling.
pub(super) fn value_line(
    line: &ValueLine,
    size: crate::theme::scale::TextStyle,
    exact: bool,
    cx: &App,
) -> Div {
    div()
        .min_w_0()
        .text_size(size.size)
        .line_height(size.line_height)
        .text_color(Palette::of(cx).text.muted)
        .child(crate::composer::reviewed_value::line(line, exact, cx))
}

pub(super) fn grant_scope(scope: &ValueLine, exact: bool, cx: &App) -> impl IntoElement {
    value_line(scope, typography::CAPTION, exact, cx)
        .id("permission-grant-scope")
        .test_support()
        .role(Role::Note)
        .aria_label(SharedString::from(scope.text().to_owned()))
}

pub(super) fn launch_context(context: &LaunchContext, exact: bool, cx: &App) -> Div {
    let lines = [
        ("permission-review-context", Some(&context.summary)),
        ("permission-review-narrowing", context.narrowing.as_ref()),
        ("permission-review-folder", context.folder.as_ref()),
    ];
    v_flex().children(lines.into_iter().filter_map(|(id, line)| {
        let line = line?;
        Some(
            value_line(line, typography::SMALL, exact, cx)
                .id(id)
                .test_support()
                .role(Role::Group)
                .aria_label(SharedString::from(line.text().to_owned())),
        )
    }))
}
