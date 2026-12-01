//! The pending permission request above the composer: a raised card with
//! the attention edge, the question and whose it is, the exact target in a
//! sunken well, then one primary choice, quiet others and the refusal apart.

use avcode_events::{PermissionId, PermissionOptionKind, ToolKind};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::conversation::child_card;
use crate::surface::{EtchedSeparator, IconButton, StatusPill, TextureCard, appear};
use crate::theme::scale::{border, column, control, icon, radius, space, typography};
use crate::theme::tokens::{Palette, StateKind};
use crate::thread::Item;
use crate::thread_tab::ThreadTab;
use crate::view::WorkspaceView;
use crate::view::permissions::Availability;
use crate::{permission, tool_card};

mod actions;
mod delegation;
mod preview;
pub(crate) mod target;

pub(crate) fn render(
    tab: &ThreadTab,
    focus: &FocusHandle,
    id: &PermissionId,
    availability: Availability,
    layout: target::Layout,
    cx: &Context<WorkspaceView>,
) -> Option<AnyElement> {
    if availability == Availability::Resolved {
        return Some(resolved_card(cx));
    }
    let thread = tab.copy.borrow();
    let count = thread.pending_decision_count();
    let page = thread
        .pending_decisions()
        .iter()
        .position(|pending| matches!(pending, crate::thread::questions::DecisionId::Permission(value) if value == id))?;
    let Item::Permission {
        tool_call,
        options,
        grant,
        target: typed,
        subagent,
        ..
    } = thread.pending_permission(id)?
    else {
        return None;
    };
    let agent = subagent
        .as_deref()
        .and_then(|owner| thread.native.get(owner));
    let call = thread.permission_tool(id);
    let delegated = call
        .filter(|call| call.kind == ToolKind::Delegate)
        .and_then(|call| {
            thread
                .delegations
                .for_tool(&call.id)
                .map(|card| (call, card))
        });
    let details = delegated.and_then(|(call, card)| {
        let expanded = card.item.is_some() && card.item == tab.conversation.delegation_preview;
        delegation::review(card, call, &tab.info.id, expanded, cx)
    });
    let item = delegated.and_then(|(_, card)| card.item).or(*tool_call);
    let link = actions::show_call(&tab.info.id, id, subagent.as_deref(), item, cx);
    let kind = call.map(|call| call.kind);
    let heading = Heading {
        icon: if delegated.is_some() {
            child_card::DELEGATED_MARK
        } else {
            kind.map_or("icons/shield.svg", tool_card::kind_icon)
        },
        title: question(kind, delegated.is_some()),
        owner: agent.map(|agent| {
            format!(
                "Requested by {}",
                permission::visible_controls(&agent.title)
            )
        }),
        count,
        page,
        availability,
    };
    let body = if availability == Availability::Loading {
        div()
            .text_size(typography::SMALL.size)
            .child("Loading the tool call from history…")
    } else {
        details.unwrap_or_else(|| {
            let details = permission::review_details(call, grant.as_deref(), typed.as_ref());
            target::review(&details, &tab.info.id, id, layout, cx)
        })
    };
    let choices = div()
        .id(SharedString::from(format!(
            "permission-{}-{}",
            tab.info.id, id.0
        )))
        .child(actions::row(
            &tab.info.id,
            id,
            permission::offered_choices(options).filter(|(option, _)| {
                option.kind != PermissionOptionKind::AllowAlways || grant.is_some()
            }),
            link,
            actions::Look { availability },
            cx,
        ));
    let key = SharedString::from(format!("permission-appear-{}-{}", tab.info.id, id.0));
    Some(card(focus, key, heading, body, choices, cx))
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
    let card = div()
        .id("permission-decision")
        .test_support()
        .role(Role::Group)
        .aria_label("Pending permission request")
        .track_focus(focus)
        .w_full()
        .rounded(radius::LG + border::EMPHASIS)
        .border(border::EMPHASIS)
        .border_color(transparent_black())
        .focus_visible(|card| card.border_color(palette.accent.focus_ring))
        .child(
            TextureCard::raised()
                .state_border(StateKind::Attention)
                .child(header(heading, cx))
                .child(EtchedSeparator)
                .child(
                    v_flex()
                        .w_full()
                        .px(column::CARD_INSET)
                        .pt(column::CARD_INSET)
                        .gap(space::SM)
                        .child(body),
                )
                .child(choices),
        );
    appear(key, div().w_full().child(card)).into_any_element()
}

/// The place of an answered request until the next one arrives: one quiet
/// line, so the answer reads as done and nothing new asks for attention.
fn resolved_card(cx: &App) -> AnyElement {
    let palette = Palette::of(cx);
    h_flex()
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
        .child("Answered")
        .into_any_element()
}

/// The card's state, the one place a pending request names itself: what it
/// needs while it waits, and that the answer is on its way once given.
pub(crate) fn state_pill(sending: bool) -> StatusPill {
    if sending {
        StatusPill::new(StateKind::Working, "Sending…").icon("icons/loader-circle.svg")
    } else {
        StatusPill::new(StateKind::Attention, "Needs you").icon("icons/triangle-alert.svg")
    }
}

/// What the header of a permission card says.
struct Heading {
    icon: &'static str,
    title: &'static str,
    owner: Option<String>,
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

fn header(heading: Heading, cx: &Context<WorkspaceView>) -> Div {
    let palette = Palette::of(cx);
    h_flex()
        .w_full()
        .min_h(control::BUTTON_MD)
        .px(space::MD)
        .py(space::XS)
        .gap(space::SM)
        .child(
            svg()
                .path(heading.icon)
                .size(icon::SM)
                .flex_none()
                .text_color(palette.state.attention.mark),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .text_size(typography::LABEL.size)
                        .line_height(typography::LABEL.line_height)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(palette.text.primary)
                        .child(heading.title),
                )
                .children(heading.owner.map(|owner| {
                    div()
                        .truncate()
                        .text_size(typography::SMALL.size)
                        .line_height(typography::SMALL.line_height)
                        .text_color(palette.text.muted)
                        .child(owner)
                })),
        )
        .when(heading.count > 1, |row| {
            row.child(
                h_flex()
                    .flex_none()
                    .gap(space::XXS)
                    .child(
                        IconButton::new(
                            "permission-prev",
                            "icons/chevron-left.svg",
                            "Previous permission request",
                        )
                        .compact()
                        .on_click(cx.listener(|view, _, _, cx| view.step_permission(true, cx))),
                    )
                    .child(
                        div()
                            .text_size(typography::SMALL.size)
                            .text_color(palette.text.secondary)
                            .child(format!("{} of {}", heading.page + 1, heading.count)),
                    )
                    .child(
                        IconButton::new(
                            "permission-next",
                            "icons/chevron-right.svg",
                            "Next permission request",
                        )
                        .compact()
                        .on_click(cx.listener(|view, _, _, cx| view.step_permission(false, cx))),
                    ),
            )
        })
        .child(state_pill(heading.availability == Availability::Sending))
}
