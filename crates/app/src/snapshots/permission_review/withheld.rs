//! A request whose input the log left out for size is never allowed unseen:
//! the card, its shortcuts and Needs you keep Allow off, and refusing stays
//! possible.

use std::time::Duration;

use avcode_engine::{EngineConfig, PermissionDetails, Script};
use avcode_events::{
    PermissionId, PermissionOption, PermissionOptionId, PermissionOptionKind, PermissionTarget,
    ThreadEvent, ToolCall, ToolCallId, ToolKind,
};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{ScrollDelta, point, px, size};

use super::{Fixture, Result};
use crate::permission::allow_rule::{Blocked, Shown};
use crate::thread::questions::DecisionId;

const SCRIPT: &str = "permission-withheld-input";
const PATH: &str = "src/large.rs";

/// The end of the edit read back from the saved original.
const TAIL: &str = "the-saved-edit-ends-here";

fn configured(saved: bool) -> EngineConfig {
    let id = ToolCallId::new(SCRIPT);
    let mut call = ToolCall::new(id.clone(), "Edit src/large.rs", ToolKind::Edit);
    if saved {
        // Over the inline budget: the log keeps the path and saves the
        // whole edit beside it.
        let content = format!("{}{TAIL}", "x".repeat(70_000));
        call.raw_input =
            Some(serde_json::json!({ "file_path": PATH, "content": content }).to_string());
    } else {
        // The log's preview of an edit whose raw input was over its budget
        // and was not saved: the path survives, the edit itself does not.
        call.payload.raw_input_bytes = Some(70_000);
    }
    let options = [
        ("allow", "Allow once", PermissionOptionKind::AllowOnce),
        ("reject", "Decline", PermissionOptionKind::RejectOnce),
    ]
    .map(|(id, label, kind)| PermissionOption {
        id: PermissionOptionId::new(id),
        label: label.into(),
        kind,
    });
    let script = Script::new()
        .emit(Duration::ZERO, ThreadEvent::ToolCall(call))
        .ask_permission_with_details(
            Duration::ZERO,
            id,
            options.to_vec(),
            PermissionDetails {
                kind: ToolKind::Edit,
                target: Some(PermissionTarget::Path { path: PATH.into() }),
                ..Default::default()
            },
        );
    EngineConfig::default()
        .script_delay_factor(0.)
        .script(SCRIPT, script)
}

pub(super) fn check() -> Result<()> {
    let (mut fixture, id) = opened(false)?;
    card(&mut fixture, &id)?;
    attention(&mut fixture, &id)?;
    read_back()
}

fn opened(saved: bool) -> Result<(Fixture, PermissionId)> {
    let mut fixture = Fixture::with_config(
        configured(saved),
        size(px(1080.), px(760.)),
        ThemeMode::Light,
    )?;
    fixture.start(SCRIPT, None)?;
    fixture.prompt("Apply the prepared edit.")?;
    fixture.wait("the withheld request", |view| {
        view.active_tab()
            .is_some_and(|tab| tab.copy.borrow().pending_count() == 1)
    })?;
    fixture.permission_ready()?;
    let id = fixture
        .read(|view| {
            view.active_tab()
                .and_then(|tab| tab.copy.borrow().pending_decisions().into_iter().next())
        })
        .and_then(|decision| match decision {
            DecisionId::Permission(id) => Some(id),
            DecisionId::Question(_) => None,
        })
        .ok_or("the withheld request")?;
    Ok((fixture, id))
}

/// A saved original is read back. The card shows its head and tail, so
/// Allow stays off (by click and by ⌘1) until the person opens the full
/// input and scrolls to its end; then it answers, after the usual settling time.
fn read_back() -> Result<()> {
    let (mut fixture, id) = opened(true)?;
    let saved = fixture.read(|view| {
        view.active_tab().is_some_and(|tab| {
            tab.copy
                .borrow()
                .permission_tool(&id)
                .is_some_and(|call| call.raw_input.is_none() && call.payload.raw_input_at.is_some())
        })
    });
    if !saved {
        return Err("the log did not keep the large edit aside as a saved original".into());
    }
    fixture.wait("the withheld input read back", |view| {
        view.active_tab().is_some_and(|tab| {
            tab.permission_review(&id)
                .is_some_and(|review| review.blocked_as(Shown::Whole).is_none())
        })
    })?;
    fixture.permission_ready()?;
    let (shortened, disabled, note) = shown(&mut fixture)?;
    if !shortened || disabled != Some(true) || note.as_deref() != Some(Blocked::Shortened.words()) {
        return Err(format!(
            "the shortened read-back offered Allow: shortened {shortened}, disabled \
             {disabled:?}, note {note:?}"
        )
        .into());
    }
    fixture.window(|window, cx| {
        window.click("permission-allow", cx);
        window.press("cmd-1", cx);
    })?;
    fixture.frame()?;
    if sent(&mut fixture, &id) {
        return Err("Allow answered a request whose middle was folded away".into());
    }
    fixture.click("permission-expand-target")?;
    fixture.frame()?;
    fixture.permission_ready()?;
    let (shortened, disabled, note) = shown(&mut fixture)?;
    if shortened || disabled != Some(true) || note.is_none() {
        return Err("the opened read-back did not require scrolling to its end".into());
    }
    fixture.window(|window, cx| {
        window.press("cmd-1", cx);
    })?;
    fixture.frame()?;
    if sent(&mut fixture, &id) {
        return Err("Allow answered a read-back whose end was still offscreen".into());
    }
    fixture.window(|window, cx| {
        window.scroll(
            "permission-review-scrollbox",
            ScrollDelta::Pixels(point(px(0.), px(-100_000.))),
            cx,
        );
    })?;
    fixture.permission_ready()?;
    let (shortened, disabled, note) = shown(&mut fixture)?;
    if shortened || disabled == Some(true) || note.is_some() {
        return Err(format!(
            "the full read-back was not offered Allow: shortened {shortened}, disabled \
             {disabled:?}, note {note:?}"
        )
        .into());
    }
    fixture.click("permission-allow")?;
    fixture.frame()?;
    if !sent(&mut fixture, &id) {
        return Err("Allow did not answer a request shown whole".into());
    }
    Ok(())
}

/// Whether the card shows the input shortened (or without the end of the
/// read-back edit), whether Allow is off, and the words under the review.
fn shown(fixture: &mut Fixture) -> Result<(bool, Option<bool>, Option<String>)> {
    fixture.window(|window, _| {
        let input = window
            .find("permission-details")
            .label()
            .map(str::to_owned)
            .unwrap_or_default()
            + &window
                .try_find("permission-full-input")
                .and_then(|input| input.label().map(str::to_owned))
                .unwrap_or_default();
        (
            input.contains("characters hidden") || !input.contains(TAIL),
            window.find("permission-allow").disabled(),
            window
                .try_find("permission-withheld")
                .and_then(|note| note.label().map(str::to_owned)),
        )
    })
}

/// The card says why Allow is off; neither a click nor ⌘1 or ⌘2 allows.
fn card(fixture: &mut Fixture, id: &PermissionId) -> Result<()> {
    let (note, disabled) = fixture.window(|window, _| {
        (
            window.find("permission-withheld").visible(),
            window.find("permission-allow").disabled(),
        )
    })?;
    if !note || disabled != Some(true) {
        return Err("the card offered Allow for a request it cannot show in full".into());
    }
    fixture.window(|window, cx| {
        window.click("permission-allow", cx);
        window.press("cmd-1", cx);
        window.press("cmd-2", cx);
    })?;
    fixture.frame()?;
    if sent(fixture, id) {
        return Err("the card allowed a request whose input it cannot show".into());
    }
    Ok(())
}

/// Needs you shows the same note and keeps Allow off; Decline still answers.
fn attention(fixture: &mut Fixture, id: &PermissionId) -> Result<()> {
    fixture.click("needs-you")?;
    fixture.wait("the withheld request on Needs you", |view| {
        view.snapshot_attention_reviews_ready()
    })?;
    fixture.permission_ready()?;
    let thread = fixture
        .read(|view| view.active_tab().map(|tab| tab.info.id.clone()))
        .ok_or("the open thread")?;
    let allow = format!("answer-{thread}-{}-allow", id.0);
    let (note, disabled) = fixture.window(|window, _| {
        (
            window.find("permission-withheld").visible(),
            window.find(allow.clone()).disabled(),
        )
    })?;
    if !note || disabled != Some(true) {
        return Err("Needs you offered Allow for a request it cannot show in full".into());
    }
    fixture.window(|window, cx| window.click(allow, cx))?;
    fixture.frame()?;
    if sent(fixture, id) {
        return Err("Needs you allowed a request whose input it cannot show".into());
    }
    fixture.click(format!("answer-{thread}-{}-reject", id.0))?;
    fixture.frame()?;
    if !sent(fixture, id) {
        return Err("Decline did not answer a request whose input is withheld".into());
    }
    Ok(())
}

fn sent(fixture: &mut Fixture, id: &PermissionId) -> bool {
    fixture.read(|view| view.snapshot_permission_sent(id))
}
