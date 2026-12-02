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
use gpui_kit::component::button::Button;
use gpui_kit::component::h_flex;
use gpui_kit::component::{Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::permission::allow_rule::Presented;
use crate::surface::press::Press;
use crate::surface::texture_button::{self, Dress, Scale, Tone, texture};
use crate::surface::{KeyCap, settling};
use crate::theme::scale::{border, control, dock, radius, request_card, space, typography};
use crate::theme::tokens::Palette;
use crate::thread::Item;
use crate::thread_tab::ThreadTab;
use crate::view::WorkspaceView;
use crate::view::permissions::{Availability, SETTLING_TIME};

/// How the choices take input and look while the card is not ready.
#[derive(Clone, Copy)]
pub(super) struct Look {
    pub(super) availability: Availability,
    /// The permission rule does not let it be allowed now: its allowing
    /// choices take no input, and refusing stays possible.
    pub(super) blocked: bool,
    pub(super) presented: Option<Presented>,
    /// The deck is wide enough for the key caps; narrow, the choices drop
    /// them and tighten so the refusal is never cut.
    pub(super) key_caps: bool,
}

impl Look {
    fn disabled(self) -> bool {
        self.availability != Availability::Ready
    }

    fn settling(self) -> bool {
        self.availability == Availability::Settling
    }

    /// Whether this choice takes no input: the card is not ready, or the
    /// choice would allow a request the permission rule blocks.
    fn blocks(self, kind: PermissionOptionKind) -> bool {
        self.disabled()
            || (self.blocked
                && matches!(
                    kind,
                    PermissionOptionKind::AllowOnce | PermissionOptionKind::AllowAlways
                ))
    }
}

pub(super) fn row<'a>(
    thread: &ThreadId,
    id: &PermissionId,
    choices: impl Iterator<Item = (&'a PermissionOption, &'static str)>,
    link: Option<Press<Button>>,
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
    let only_allow = refuse
        .is_empty()
        .then(|| only_allow_note(look.key_caps, cx));
    let row = h_flex()
        .w_full()
        .flex_wrap()
        .pt(request_card::BAR_TOP)
        .px(request_card::BAR_X)
        .pb(request_card::BAR_BOTTOM)
        .gap(request_card::BAR_GAP)
        .children(allow)
        .children(link)
        .child(
            h_flex()
                .flex_none()
                .ml_auto()
                .gap(request_card::BAR_GAP)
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
fn only_allow_note(roomy: bool, cx: &App) -> impl IntoElement {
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
        .child(if roomy {
            "Can only be allowed · Stop ends the turn"
        } else {
            "Allow only · Stop ends the turn"
        })
        .children(roomy.then(|| KeyCap::new("⌘.")))
}

pub(super) fn show_call(
    tab: &ThreadTab,
    id: &PermissionId,
    delegated: Option<usize>,
    cx: &Context<WorkspaceView>,
) -> Option<Press<Button>> {
    let copy = tab.copy.borrow();
    let (position, subagent) = match copy.pending_permission(id) {
        Some(Item::Permission {
            tool_call,
            subagent,
            ..
        }) => (*tool_call, subagent.as_deref()),
        _ => (None, tab.decisions.permission(id)?.subagent.as_deref()),
    };
    let thread = tab.info.id.clone();
    if let Some(owner) = subagent {
        let owner = owner.to_owned();
        let id = id.clone();
        let button = Button::new("permission-show-native")
            .small()
            .label("Show subagent call")
            .on_click(cx.listener(move |view, _, window, cx| {
                view.show_native_permission(&thread, &owner, id.clone(), window, cx);
            }));
        return Some(texture_button::link(
            "permission-show-native",
            button,
            radius::SM,
            cx,
        ));
    }
    let item = delegated.or(position)?;
    let button = Button::new("permission-show-call")
        .small()
        .label("Show call")
        .on_click(cx.listener(move |view, _, window, cx| {
            view.close_native(window, cx);
            view.reveal_conversation_item(&thread, item, true, cx);
        }));
    Some(texture_button::link(
        "permission-show-call",
        button,
        radius::SM,
        cx,
    ))
}

fn choice(
    thread: &ThreadId,
    id: &PermissionId,
    option: &PermissionOption,
    label: &'static str,
    look: Look,
    cx: &Context<WorkspaceView>,
) -> Press<Button> {
    let tooltip = match option.kind {
        PermissionOptionKind::AllowOnce => format!("⌘1 · {label}"),
        PermissionOptionKind::AllowAlways => {
            format!("⌘2 · {}", crate::permission::GRANT_REVIEW_HINT)
        }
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
        reviewed_through: None,
    };
    let (tone, key) = match option.kind {
        PermissionOptionKind::AllowOnce => (Tone::Primary, Some("⌘1")),
        PermissionOptionKind::AllowAlways => (Tone::Raised, Some("⌘2")),
        PermissionOptionKind::RejectOnce => (Tone::Danger, Some("⌘3")),
        PermissionOptionKind::RejectAlways => (Tone::Danger, None),
        _ => (Tone::Raised, None),
    };
    let id = SharedString::from(format!("permission-{}", option.id.0));
    let blocked = look.blocks(option.kind);
    let button = action_size(Button::new(id.clone()), tone, look.key_caps, cx)
        .disabled(blocked)
        .tooltip(tooltip)
        .accessibility_label(label)
        .on_click(cx.listener(move |view, event, window, cx| {
            if crate::composer::accept_answer_click(event) {
                view.answer_permission(command.clone(), look.presented, window, cx);
            }
        }));
    // A settling choice keeps its own colours; the row's strength says
    // "not yet" instead of the disabled look.
    let cap = key.filter(|_| look.key_caps).map(|key| {
        let accented = tone == Tone::Primary && (!blocked || look.settling());
        let cap = if accented {
            KeyCap::new(key).on_accent()
        } else {
            KeyCap::new(key)
        };
        // The accent cap has a border. Keep that width when the cap is muted.
        div()
            .flex_none()
            .when(tone == Tone::Primary && !accented, |cap| {
                cap.px(border::STANDARD)
            })
            .child(cap)
    });
    let button = button.child(
        h_flex()
            .items_center()
            .gap(dock::PILL_GAP)
            .child(texture_button::label(label))
            .children(cap),
    );
    // A settling choice keeps its look and takes no pointer; one that is
    // sending, or that would allow input not shown, dims.
    let dimmed = blocked && !look.settling();
    let dress = Dress::new(tone, Scale::Regular).dimmed(dimmed, dock::DISABLED);
    texture_button::press(id, button, dress, cx).disabled(blocked)
}

pub(in crate::composer) fn action_size(
    button: Button,
    tone: Tone,
    roomy: bool,
    cx: &App,
) -> Button {
    use crate::theme::scale::deck::{ACTION_HEIGHT, ACTION_HEIGHT_NARROW};
    texture(button, tone, Scale::Regular, cx)
        .h(if roomy {
            ACTION_HEIGHT
        } else {
            ACTION_HEIGHT_NARROW
        })
        .font_weight(FontWeight(550.))
}
