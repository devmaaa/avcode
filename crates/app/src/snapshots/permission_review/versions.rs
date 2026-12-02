//! Exercise controls from the previous paint after the thread copy advances.

use std::time::Duration;

use avcode_engine::{EngineConfig, PermissionDetails, Script};
use avcode_events::{
    EngineEvent, PermissionId, PermissionOption, PermissionOptionId, PermissionOptionKind, Seq,
    ThreadEvent, ThreadId, ThreadLogEntry, ToolCall, ToolCallId, ToolCallUpdate, ToolKind,
};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    App, ElementId, InputEvent as _, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Window, px, size,
};

use super::{Fixture, Result};

const SCRIPT: &str = "permission-version";

#[derive(Clone, Copy, Debug)]
enum Door {
    Card,
    GrantButton,
    OnceKey,
    GrantKey,
    /// The front card again after the deck was tucked and opened.
    Untucked,
    UntuckedKey,
    NeedsYou,
    NeedsYouKey,
}

impl Door {
    fn attention(self) -> bool {
        matches!(self, Self::NeedsYou | Self::NeedsYouKey)
    }

    fn untucked(self) -> bool {
        matches!(self, Self::Untucked | Self::UntuckedKey)
    }

    fn button(self, thread: &ThreadId, id: &PermissionId) -> ElementId {
        match self {
            Self::Card | Self::OnceKey | Self::Untucked | Self::UntuckedKey => {
                "permission-allow".into()
            }
            Self::GrantButton | Self::GrantKey => "permission-always".into(),
            Self::NeedsYou | Self::NeedsYouKey => format!("answer-{thread}-{}-allow", id.0).into(),
        }
    }

    fn shortcut(self) -> Option<&'static str> {
        match self {
            Self::OnceKey | Self::UntuckedKey => Some("cmd-1"),
            Self::GrantKey => Some("cmd-2"),
            Self::NeedsYouKey => Some("space"),
            _ => None,
        }
    }
}

fn initial_call() -> ToolCall {
    let mut call = ToolCall::new(
        ToolCallId::new(SCRIPT),
        "Check the folder",
        ToolKind::Execute,
    );
    call.raw_input = Some(r#"{"command":"ls"}"#.into());
    call
}

fn configured() -> EngineConfig {
    let call = initial_call();
    let id = call.id.clone();
    let options = [
        ("allow", PermissionOptionKind::AllowOnce),
        ("always", PermissionOptionKind::AllowAlways),
        ("reject", PermissionOptionKind::RejectOnce),
    ]
    .map(|(id, kind)| PermissionOption {
        id: PermissionOptionId::new(id),
        label: id.into(),
        kind,
    });
    let script = Script::new()
        .emit(Duration::ZERO, ThreadEvent::ToolCall(call))
        .ask_permission_with_details(
            Duration::ZERO,
            id,
            options.to_vec(),
            PermissionDetails {
                kind: ToolKind::Execute,
                grant: Some("ls".into()),
                ..Default::default()
            },
        );
    EngineConfig::default()
        .script_delay_factor(0.)
        .script(SCRIPT, script)
}

pub(super) fn check() -> Result<()> {
    let mut failures = Vec::new();
    for door in [
        Door::Card,
        Door::GrantButton,
        Door::OnceKey,
        Door::GrantKey,
        Door::Untucked,
        Door::UntuckedKey,
        Door::NeedsYou,
        Door::NeedsYouKey,
    ] {
        if let Err(error) = exercise(door, false) {
            failures.push(error.to_string());
        }
    }
    if failures.is_empty() {
        exercise(Door::NeedsYouKey, true)
    } else {
        Err(failures.join("\n").into())
    }
}

fn exercise(door: Door, allow_current: bool) -> Result<()> {
    let mut fixture =
        Fixture::with_config(configured(), size(px(1080.), px(760.)), ThemeMode::Light)?;
    let thread = fixture.start(SCRIPT, None)?;
    fixture.prompt("Check the folder")?;
    fixture.wait("permission summary for the changed review", |view| {
        view.delegation_summary(&thread)
            .is_some_and(|summary| !summary.pending_permissions.is_empty())
    })?;
    let id = fixture
        .read(|view| {
            let summary = view.delegation_summary(&thread)?;
            let pending = summary.pending_permissions.first()?;
            Some(pending.id.clone())
        })
        .ok_or("the pending permission summary")?;
    prepare_door(&mut fixture, door, &thread, &id)?;
    let button = door.button(&thread, &id);
    if !fixture.window(|window, _| {
        window.try_find(button.clone()).is_some_and(|button| {
            button.visible()
                && button.disabled() != Some(true)
                && (!matches!(door, Door::NeedsYouKey) || button.focused() == Some(true))
        })
    })? {
        return Err(format!("{door:?}: the drawn Allow control was not ready").into());
    }
    let view = fixture.view.clone();
    fixture.window(|window, cx| -> Result<()> {
        let point = window.find(button.clone()).bounds().center();
        let changed = view.update(cx, |view, cx| {
            let Some(seq) = view
                .active_tab()
                .and_then(|tab| tab.copy.borrow().last_seq())
            else {
                return false;
            };
            let Some(pending) = view
                .delegation_summary(&thread)
                .and_then(|summary| {
                    summary
                        .pending_permissions
                        .iter()
                        .find(|pending| pending.id == id)
                })
                .cloned()
            else {
                return false;
            };
            let change = change(seq.next());
            view.apply_batch(
                vec![EngineEvent::Thread {
                    thread: thread.clone(),
                    entry: change.clone(),
                }],
                window,
                cx,
            );
            let Some(request) = view
                .active_tab()
                .and_then(|tab| tab.snapshot_permission_read(&id))
            else {
                return false;
            };
            view.apply_batch(
                vec![changed_evidence(&thread, pending, request, change)],
                window,
                cx,
            );
            view.active_tab()
                .and_then(|tab| tab.permission_review(&id))
                .is_some_and(|review| review.details.target == "pwd")
        });
        if !changed {
            return Err(format!("{door:?}: the update did not reach the thread copy").into());
        }
        activate_last_paint(door, point, window, cx)
    })??;
    if fixture.read(|view| view.snapshot_permission_sent(&id)) {
        return Err(format!(
            "{door:?}: the old paint sent an allowing answer after the input changed"
        )
        .into());
    }
    fixture.frame()?;
    assert_new_review(&mut fixture, door)?;
    if allow_current {
        fixture.permission_ready()?;
    }
    let after = if allow_current {
        button
    } else if door.attention() {
        format!("answer-{thread}-{}-reject", id.0).into()
    } else {
        "permission-reject".into()
    };
    fixture.click(after)?;
    if !fixture.read(|view| view.snapshot_permission_sent(&id)) {
        return Err(
            format!("{door:?}: the new decision did not send (allow={allow_current})").into(),
        );
    }
    Ok(())
}

// The test convenience helpers paint before dispatch. Exercise the input tree
// that was visible when the update reached the model.
fn activate_last_paint(
    door: Door,
    position: Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
) -> Result<()> {
    if let Some(key) = door.shortcut() {
        let keystroke = Keystroke::parse_with_os(key, cx.platform_info().os)?;
        window.dispatch_event(
            KeyDownEvent {
                keystroke: keystroke.clone(),
                is_held: false,
                prefer_character_input: false,
            }
            .to_platform_input(),
            cx,
        );
        window.dispatch_event(KeyUpEvent { keystroke }.to_platform_input(), cx);
    } else {
        let modifiers = Modifiers::default();
        window.dispatch_event(
            MouseMoveEvent {
                position,
                pressed_button: None,
                modifiers,
            }
            .to_platform_input(),
            cx,
        );
        window.dispatch_event(
            MouseDownEvent {
                position,
                button: MouseButton::Left,
                modifiers,
                click_count: 1,
                first_mouse: false,
            }
            .to_platform_input(),
            cx,
        );
        window.dispatch_event(
            MouseUpEvent {
                position,
                button: MouseButton::Left,
                modifiers,
                click_count: 1,
            }
            .to_platform_input(),
            cx,
        );
    }
    Ok(())
}

fn prepare_door(
    fixture: &mut Fixture,
    door: Door,
    thread: &ThreadId,
    id: &PermissionId,
) -> Result<()> {
    if door.attention() {
        // The old Needs you projection held a separate replay for this exact case.
        fixture.update(|view, _, cx| view.snapshot_evict(thread, cx))?;
        fixture.click("needs-you")?;
        fixture.wait("Needs you reviews an evicted thread", |view| {
            view.snapshot_attention_reviews_ready()
        })?;
        if matches!(door, Door::NeedsYouKey) {
            fixture.update(|view, window, cx| {
                view.snapshot_focus_attention_permission(thread, id, window, cx);
            })?;
        }
    } else if door.untucked() {
        fixture.update(|view, window, cx| view.tuck_deck(window, cx))?;
        fixture.frame()?;
        fixture.click("deck-tucked")?;
        fixture.frame()?;
    }
    fixture.permission_ready()
}

fn change(seq: Seq) -> ThreadLogEntry {
    let mut update = ToolCallUpdate::new(ToolCallId::new(SCRIPT));
    update.raw_input = Some(r#"{"command":"pwd"}"#.into());
    ThreadLogEntry {
        seq,
        time_ms: 0,
        event: ThreadEvent::ToolCallUpdate(update),
    }
}

// Deliver a prepared reply through the normal request receipt while the
// previous frame is still mounted. The long-thread check uses the real engine.
fn changed_evidence(
    thread: &ThreadId,
    pending: avcode_events::PendingPermissionSummary,
    request: avcode_events::RequestId,
    update: ThreadLogEntry,
) -> EngineEvent {
    let id = pending.id;
    let seq = pending.seq;
    let saved = ThreadEvent::PermissionRequest {
        id: id.clone(),
        tool_call: pending.tool_call,
        options: pending.options,
        grant: Some("ls".into()),
        subagent: None,
        target: Some(avcode_events::PermissionTarget::Review {
            description: avcode_events::PermissionDescription::Prepared,
            scope: None,
            target: None,
        }),
    };
    EngineEvent::PermissionReview {
        thread: thread.clone(),
        id,
        seq,
        scope_start: Seq(seq.0 - 1),
        request,
        version: Some(update.seq),
        other_waiting: 0,
        entries: vec![
            ThreadLogEntry {
                seq: Seq(seq.0 - 1),
                time_ms: 0,
                event: ThreadEvent::ToolCall(initial_call()),
            },
            ThreadLogEntry {
                seq,
                time_ms: 0,
                event: saved,
            },
            update,
        ],
    }
}

fn assert_new_review(fixture: &mut Fixture, door: Door) -> Result<()> {
    if !fixture.window(|window, _| {
        window
            .try_find("permission-details")
            .and_then(|details| details.label().map(str::to_owned))
            .is_some_and(|details| details.contains("pwd"))
            && window
                .try_find("permission-changed")
                .is_some_and(|notice| notice.visible())
    })? {
        return Err(format!("{door:?}: the card did not show the changed input and notice").into());
    }
    Ok(())
}
