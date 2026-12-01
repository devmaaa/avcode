//! The permission card's choices: one primary ("Allow once") with its key
//! cap, the other allowing choices quiet, the way to the call as a link, and
//! the refusal set apart at the far end. When the harness offered no refusal
//! the far end says so in quiet words, and that Stop ends the turn.
//!
//! While a new request settles, the choices keep their own look but take no
//! input, and rise to full strength over the settling time.

use avcode_events::{
    Command, PermissionId, PermissionOption, PermissionOptionKind, PermissionOutcome, ThreadId,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::h_flex;
use gpui_kit::component::{Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::surface::{KeyCap, settling};
use crate::theme::scale::{column, control, space, typography};
use crate::theme::tokens::Palette;
use crate::view::WorkspaceView;
use crate::view::permissions::{Availability, SETTLING_TIME};

/// How the choices take input and look while the card is not ready.
#[derive(Clone, Copy)]
pub(super) struct Look {
    pub(super) availability: Availability,
}

impl Look {
    fn disabled(self) -> bool {
        self.availability != Availability::Ready
    }

    fn settling(self) -> bool {
        self.availability == Availability::Settling
    }
}

pub(super) fn row<'a>(
    thread: &ThreadId,
    id: &PermissionId,
    choices: impl Iterator<Item = (&'a PermissionOption, &'static str)>,
    link: Option<Button>,
    look: Look,
    cx: &Context<WorkspaceView>,
) -> AnyElement {
    let mut allow = Vec::new();
    let mut refuse = Vec::new();
    for (option, label) in choices {
        let button = choice(thread, id, option, label, look, cx);
        match option.kind {
            PermissionOptionKind::RejectOnce | PermissionOptionKind::RejectAlways => {
                refuse.push(button);
            }
            _ => allow.push(button),
        }
    }
    let only_allow = refuse.is_empty().then(|| only_allow_note(cx));
    let row = h_flex()
        .w_full()
        .flex_wrap()
        .px(column::CARD_INSET)
        .py(column::CARD_INSET)
        .gap(space::XS)
        .children(allow)
        .children(link)
        .child(
            h_flex()
                .flex_none()
                .ml_auto()
                .gap(space::XS)
                .children(refuse)
                .children(only_allow),
        );
    settle(row, thread, id, look, cx)
}

/// While the request settles the row rises to full strength.
fn settle(row: Div, thread: &ThreadId, id: &PermissionId, look: Look, cx: &App) -> AnyElement {
    settling(
        SharedString::from(format!("permission-settle-{thread}-{}", id.0)),
        row,
        look.settling(),
        SETTLING_TIME,
        cx,
    )
}

/// The far end of a request the harness offered no refusal for.
fn only_allow_note(cx: &App) -> impl IntoElement {
    let palette = Palette::of(cx);
    h_flex()
        .id("permission-only-allow")
        .test_support()
        .role(Role::Note)
        .aria_label("This request can only be allowed. Stop ends the turn: Command-period.")
        .min_h(control::BUTTON_SM)
        .gap(space::XS)
        .text_size(typography::SMALL.size)
        .line_height(typography::SMALL.line_height)
        .text_color(palette.text.muted)
        .child("Can only be allowed · Stop ends the turn")
        .child(KeyCap::new("⌘."))
}

pub(super) fn show_call(
    thread: &ThreadId,
    id: &PermissionId,
    subagent: Option<&str>,
    item: Option<usize>,
    cx: &Context<WorkspaceView>,
) -> Option<Button> {
    let thread = thread.clone();
    let link = Palette::of(cx).text.link;
    if let Some(owner) = subagent {
        let owner = owner.to_owned();
        let id = id.clone();
        return Some(
            Button::new("permission-show-native")
                .ghost()
                .small()
                .text_color(link)
                .label("Show subagent call")
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.show_native_permission(&thread, &owner, id.clone(), window, cx);
                })),
        );
    }
    let item = item?;
    Some(
        Button::new("permission-show-call")
            .ghost()
            .small()
            .text_color(link)
            .label("Show call")
            .on_click(cx.listener(move |view, _, window, cx| {
                view.close_native(window, cx);
                view.reveal_conversation_item(&thread, item, true, cx);
            })),
    )
}

fn choice(
    thread: &ThreadId,
    id: &PermissionId,
    option: &PermissionOption,
    label: &'static str,
    look: Look,
    cx: &Context<WorkspaceView>,
) -> Button {
    let tooltip = match option.kind {
        PermissionOptionKind::AllowOnce => format!("⌘1 · {label}"),
        PermissionOptionKind::AllowAlways => format!("⌘2 · {label}"),
        PermissionOptionKind::RejectOnce => format!("⌘3 · {label}"),
        _ => label.to_owned(),
    };
    let command = Command::AnswerPermission {
        thread: thread.clone(),
        id: id.clone(),
        outcome: PermissionOutcome::Selected {
            option: option.id.clone(),
        },
        request: None,
    };
    let button = Button::new(SharedString::from(format!("permission-{}", option.id.0)))
        .small()
        .label(label)
        .disabled(look.disabled())
        .tooltip(tooltip)
        .on_click(cx.listener(move |view, _, window, cx| {
            view.answer_permission(command.clone(), window, cx);
        }));
    let palette = Palette::of(cx);
    // A settling choice keeps its own colours; the row's strength says
    // "not yet" instead of the disabled look.
    let settling = look.settling();
    match option.kind {
        PermissionOptionKind::AllowOnce => button
            .primary()
            .child(if look.disabled() && !settling {
                KeyCap::new("⌘1")
            } else {
                KeyCap::new("⌘1").on_accent()
            })
            .when(settling, |button| {
                button
                    .bg(palette.accent.fill)
                    .text_color(palette.text.on_accent)
            }),
        PermissionOptionKind::RejectOnce | PermissionOptionKind::RejectAlways => button
            .ghost()
            .when(settling, |button| button.text_color(palette.text.primary)),
        _ => button.outline().when(settling, |button| {
            button
                .text_color(palette.text.primary)
                .border_color(palette.surface.divider)
        }),
    }
}
