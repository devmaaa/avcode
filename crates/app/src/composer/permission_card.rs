//! A waiting permission request as the Decision Deck's front card: the
//! question, the pager and the tuck control, the exact
//! target in a sunken well, then one primary choice, quiet others and the
//! refusal apart. The card tells the permission rule what it drew and
//! whether all of it was measured on screen; the rule decides.

use avcode_events::{PermissionId, PermissionOption, PermissionOptionKind, ThreadId, ToolKind};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::composer::deck::fit::{self, Fit, Frame};
use crate::permission;
use crate::permission::allow_rule::{Blocked, Presentation, Presented};
use crate::permission::scroll::Exposure;
use crate::surface::{EtchedSeparator, IconButton, StatusPill, appear, attention_dot};
use crate::theme::scale::{border, control, icon, radius, request_card, space, typography};
use crate::theme::tokens::{Palette, StateKind};
use crate::thread::questions::DecisionId;
use crate::thread_tab::ThreadTab;
use crate::view::WorkspaceView;
use crate::view::permissions::Availability;

pub(super) mod actions;
mod delegation;
mod note;
mod review_tools;
mod rows;
pub(crate) use rows::ReviewFontSystem;
#[cfg(feature = "snapshots")]
pub(crate) use rows::{
    record_permission_text, take_permission_input_text, take_permission_text, take_visited_rows,
};
pub(crate) mod target;

pub(crate) fn render(
    tab: &ThreadTab,
    focus: &FocusHandle,
    id: &PermissionId,
    availability: Availability,
    (width, target_open, scroll): (Pixels, bool, &permission::scroll::ReviewScroll),
    cx: &Context<WorkspaceView>,
) -> Option<AnyElement> {
    if availability == Availability::Resolved {
        let deck = tab.conversation.deck_frame.borrow().deck;
        return Some(resolved_card(deck, cx));
    }
    let thread = tab.copy.borrow();
    let pending = tab.decisions.permission(id)?;
    let review = tab.permission_review(id)?;
    let delegated = thread.delegations.for_tool(&pending.tool_call);
    let delegated_item = delegated.and_then(|card| card.item);
    let opened = delegated_item.map_or(target_open, |item| {
        tab.conversation.delegation_preview == Some(item)
    });
    let frame = tab.conversation.deck_frame.borrow().clone();
    let scroller = scroll.open(review.source_version());
    let link = actions::show_call(tab, id, delegated_item, cx);
    let heading = Heading {
        title: question(review.kind, review.kind == Some(ToolKind::Delegate)),
        count: tab.decisions.order().len(),
        page: tab
            .decisions
            .position(&DecisionId::Permission(id.clone()))?,
        availability,
    };
    let exposure = (opened || frame.deck).then(|| scroller.exposure());
    let scroll_pending = exposure.is_some_and(|view| !view.shown);
    let paint = permission::scroll::ReviewPaint::default();
    let layout = target::Layout {
        expanded: opened,
        scroll: scroller.clone(),
        width,
        place: if frame.deck {
            target::Place::Deck
        } else {
            target::Place::Native
        },
        paint: paint.clone(),
    };
    let target::Drawn { body, form, toggle } = if let Some(item) = delegated_item {
        delegation::review(&review.details, &tab.info.id, item, layout, frame.room, cx)
    } else {
        target::review_in(&review.details, (&tab.info.id, id), layout, frame.room, cx)
    };
    let subject = (id, review.as_ref());
    let panel = (form, &frame, exposure);
    let cut = paint.shortened();
    let (presented, blocked) = review_status(tab, subject, panel, cut, availability, cx);
    let choices = choice_row(
        (&tab.info.id, id),
        &pending.options,
        review.details.scope.is_some(),
        link,
        actions::Look {
            availability,
            blocked: blocked.is_some(),
            presented,
            key_caps: frame.key_caps,
        },
        cx,
    );
    let key = SharedString::from(format!("permission-appear-{}-{}", tab.info.id, id.0));
    let measured = review_viewport(tab, id.clone(), &frame, scroller, paint);
    let retry = retry_button(tab, id, cx);
    if frame.deck {
        let body = deck_view_body(body, measured, cx);
        let choice_zone = v_flex()
            .child(note::render(
                &review,
                (form, delegated_item.is_some()),
                blocked,
                presented,
                scroll_pending,
                cx,
            ))
            .children(retry)
            .child(choices);
        Some(deck_card(
            focus,
            key,
            (header(heading, toggle, true, cx), body, choice_zone),
            cx,
        ))
    } else {
        let measuring = fit::measuring(form, &frame, &DecisionId::Permission(id.clone()));
        let reason = reasons(blocked, presented, (scroll_pending, measuring), cx);
        let body = body.children(toggle).child(reason).children(retry);
        let body = native_body(body, measured, form, opened);
        Some(card(focus, key, heading, body, choices, cx))
    }
}

fn retry_button(
    tab: &ThreadTab,
    id: &PermissionId,
    cx: &Context<WorkspaceView>,
) -> Option<AnyElement> {
    tab.permission_read_failed(id)
        .then(|| WorkspaceView::permission_retry_button(&tab.info.id, id, cx))
}

fn native_body(
    body: Div,
    measured: crate::composer::deck_view::ReviewViewport,
    form: Fit,
    opened: bool,
) -> Div {
    div()
        .on_children_prepainted(move |_, _, cx| {
            let mut exposure = if opened {
                measured.scroll.exposure()
            } else {
                Exposure {
                    shown: form == Fit::Whole,
                    ..Exposure::default()
                }
            };
            exposure.shortened |= measured.paint.shortened();
            (measured.observed)(exposure, false, cx);
        })
        .child(body)
}

fn review_status(
    tab: &ThreadTab,
    (id, review): (&PermissionId, &permission::subject::Review),
    (form, frame, exposure): (Fit, &Frame, Option<Exposure>),
    cut: bool,
    availability: Availability,
    cx: &App,
) -> (Option<Presented>, Option<Blocked>) {
    let visible = fit::all_shown(
        form,
        frame,
        &DecisionId::Permission(id.clone()),
        exposure.is_none_or(|view| view.shown),
    );
    let whole = !cut && exposure.is_none_or(|view| !view.shortened);
    let now = cx.background_executor().now();
    let presented = tab.present_permission(id, review, Presentation::new(whole, visible), now);
    let blocked = review
        .blocked(presented, now)
        .or_else(|| (availability == Availability::Settling).then_some(Blocked::Settling));
    (presented, blocked)
}

fn reasons(
    blocked: Option<Blocked>,
    presented: Option<Presented>,
    (scroll_pending, measuring): (bool, bool),
    cx: &App,
) -> Div {
    let blocked = blocked
        .filter(|why| why.display_inline())
        .filter(|why| !(measuring && *why == Blocked::Offscreen));
    v_flex()
        .children(target::changed_line(presented, cx))
        .children(blocked.map(|why| target::blocked_line(target::reason(why, scroll_pending), cx)))
}

fn deck_view_body(
    body: Div,
    measured: crate::composer::deck_view::ReviewViewport,
    cx: &App,
) -> AnyElement {
    let scroll = measured.scroll.handle.clone();
    let keyboard = measured.scroll.clone();
    let area = div()
        .id("deck-permission-body")
        .w_full()
        .px(request_card::TOP_X)
        .pr(request_card::TOP_X + space::XS)
        .track_focus(&keyboard.focus(cx))
        .role(Role::Group)
        .aria_label("Permission input. Use arrow keys or Page Up and Page Down to scroll. Use End to jump to the end.")
        .on_key_down(move |event, window, cx| target::scroll_input(event, &keyboard, window, cx))
        .child(body);
    crate::composer::deck_view::body(
        area,
        "permission-review-scrollbox",
        &scroll,
        Some(measured),
        cx,
    )
}

fn review_viewport(
    tab: &ThreadTab,
    id: PermissionId,
    frame: &Frame,
    scroll: permission::scroll::OpenReview,
    paint: permission::scroll::ReviewPaint,
) -> crate::composer::deck_view::ReviewViewport {
    let inside = frame.visible.as_ref() == Some(&DecisionId::Permission(id.clone()));
    let drawn = tab.conversation.presented.clone();
    crate::composer::deck_view::ReviewViewport {
        scroll,
        paint,
        observed: Box::new(move |exposure, moved, cx| {
            if let Some((current, shown)) = drawn.take() {
                let shown = if current == id {
                    let now = cx.background_executor().now();
                    let shown =
                        shown.with_review(!exposure.shortened, inside && exposure.shown, now);
                    if moved { shown.moved(now) } else { shown }
                } else {
                    shown
                };
                drawn.set(Some((current, shown)));
            }
        }),
    }
}

fn deck_card(
    focus: &FocusHandle,
    key: SharedString,
    (heading, body, choices): (Div, AnyElement, Div),
    cx: &Context<WorkspaceView>,
) -> AnyElement {
    let frame = div()
        .id("permission-decision")
        .test_support()
        .role(Role::Group)
        .aria_label("Pending permission request")
        .track_focus(focus);
    let head = div()
        .pt(request_card::TOP_Y)
        .pb(request_card::TOP_GAP)
        .px(request_card::TOP_X)
        .child(heading);
    let card = crate::composer::deck_view::decision(frame, head, body, choices, cx);
    appear(key, v_flex().w_full().min_h_0().child(card)).into_any_element()
}

fn choice_row(
    (thread, id): (&ThreadId, &PermissionId),
    options: &[PermissionOption],
    has_grant: bool,
    link: Option<crate::surface::press::Press<component::button::Button>>,
    look: actions::Look,
    cx: &Context<WorkspaceView>,
) -> Stateful<Div> {
    let choices = permission::offered_choices(options)
        .filter(|(option, _)| option.kind != PermissionOptionKind::AllowAlways || has_grant);
    div()
        .id(SharedString::from(format!(
            "permission-{}-{}",
            thread, id.0
        )))
        .child(actions::row(thread, id, choices, link, look, cx))
}

/// What the request's peek strip says behind the front card: the question
/// and who asks, as plain text.
pub(crate) fn peek_text(tab: &ThreadTab, id: &PermissionId) -> Option<String> {
    let pending = tab.decisions.permission(id)?;
    let kind = tab.permission_evidence(id).map(|call| call.kind);
    let title = question(kind, kind == Some(ToolKind::Delegate));
    let owner = if pending.subagent.is_some() {
        "Subagent"
    } else {
        crate::discovery::label(&tab.info.driver)
    };
    Some(format!("{title} · {owner}"))
}

fn card(
    focus: &FocusHandle,
    key: SharedString,
    heading: Heading,
    body: Div,
    choices: impl IntoElement,
    cx: &Context<WorkspaceView>,
) -> AnyElement {
    let palette = Palette::of(cx);
    let content = v_flex()
        .w_full()
        .pt(request_card::TOP_Y)
        .pb(request_card::TOP_BOTTOM)
        .px(request_card::TOP_X)
        .gap(request_card::TOP_GAP)
        .child(header(heading, None, false, cx))
        .child(body);
    let card = div()
        .id("permission-decision")
        .test_support()
        .role(Role::Group)
        .aria_label("Pending permission request")
        .track_focus(focus)
        .w_full()
        .rounded(radius::XL + border::EMPHASIS)
        .border(border::EMPHASIS)
        .border_color(transparent_black())
        .focus_visible(|card| card.border_color(palette.accent.focus_ring))
        .child(
            crate::composer::grounded_card()
                .child(content)
                .child(EtchedSeparator)
                .child(choices),
        );
    appear(key, div().w_full().child(card)).into_any_element()
}

/// The place of an answered request until the next one arrives: one quiet
/// line, so the answer reads as done and nothing new asks for attention.
fn resolved_card(deck: bool, cx: &App) -> AnyElement {
    let palette = Palette::of(cx);
    let line = h_flex()
        .id("permission-decision")
        .test_support()
        .role(Role::Status)
        .aria_label("Permission request already answered")
        .w_full()
        .min_h(control::BUTTON_SM)
        .px(space::MD)
        .gap(space::SM)
        .text_size(typography::SMALL.size)
        .line_height(typography::SMALL.line_height)
        .text_color(palette.text.muted)
        .child(
            svg()
                .path("icons/check.svg")
                .size(icon::XS)
                .flex_none()
                .text_color(palette.text.muted),
        )
        .child("Answered");
    if deck {
        return div()
            .w_full()
            .child(
                crate::composer::deck_view::sheet(div().id("permission-answered"), cx)
                    .pt(space::SM)
                    .child(line),
            )
            .into_any_element();
    }
    line.into_any_element()
}

/// The card's state once the person answered: the answer is on its way.
/// While the request waits, the attention dot (its own shape) and the
/// question in the title already say it needs the person, as the design
/// draws the header, so no pill repeats it.
pub(crate) fn state_pill(sending: bool) -> Option<StatusPill> {
    sending.then(|| StatusPill::new(StateKind::Working, "Sending…").icon("icons/loader-circle.svg"))
}

/// What the header of a permission card says.
#[derive(Clone, Copy)]
struct Heading {
    title: &'static str,
    count: usize,
    page: usize,
    availability: Availability,
}

/// The question the card asks, from the kind of tool call.
fn question(kind: Option<ToolKind>, delegation: bool) -> &'static str {
    if delegation {
        return "Start a delegated thread?";
    }
    match kind {
        Some(ToolKind::Execute) => "Run a command?",
        Some(ToolKind::Read) => "Read files?",
        Some(ToolKind::Edit | ToolKind::Move) => "Change files?",
        Some(ToolKind::Delete) => "Delete files?",
        Some(ToolKind::Fetch) => "Fetch from the web?",
        Some(ToolKind::Search) => "Search files?",
        Some(ToolKind::SwitchMode) => "Change how the harness works?",
        _ => "Allow this tool?",
    }
}

fn header(
    heading: Heading,
    toggle: Option<AnyElement>,
    deck: bool,
    cx: &Context<WorkspaceView>,
) -> Div {
    let palette = Palette::of(cx);
    h_flex()
        .w_full()
        .min_w_0()
        .gap(request_card::HEAD_GAP)
        .text_size(typography::ROW.size)
        .child(attention_dot(cx))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(palette.text.primary)
                .child(heading.title),
        )
        .children(toggle)
        .when(heading.count > 1, |row| {
            row.child(
                h_flex()
                    .flex_none()
                    .gap(request_card::PAGER_GAP)
                    .child(
                        IconButton::new(
                            "permission-prev",
                            "icons/chevron-left.svg",
                            "Previous permission request",
                        )
                        .compact()
                        .keyboard_focus()
                        .on_click(cx.listener(|view, _, _, cx| view.step_permission(true, cx))),
                    )
                    .child(
                        div()
                            .px(space::XS)
                            .text_size(typography::MICRO.size)
                            .text_color(palette.text.muted)
                            .child(format!("{} / {}", heading.page + 1, heading.count)),
                    )
                    .child(
                        IconButton::new(
                            "permission-next",
                            "icons/chevron-right.svg",
                            "Next permission request",
                        )
                        .compact()
                        .keyboard_focus()
                        .on_click(cx.listener(|view, _, _, cx| view.step_permission(false, cx))),
                    ),
            )
        })
        .children(state_pill(heading.availability == Availability::Sending))
        .when(deck, |row| {
            row.child(crate::composer::deck_view::tuck_button(cx))
        })
}
