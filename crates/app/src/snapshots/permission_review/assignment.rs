//! A delegated launch must show the assignment as recorded, including expanded controls.

use std::time::Duration;

use avcode_engine::{EngineConfig, PermissionDetails, Script};
use avcode_events::{
    DelegationRequest, DelegationSelection, EngineEvent, Harness, PermissionMode, PermissionOption,
    PermissionOptionId, PermissionOptionKind, Seq, ThreadEvent, ThreadLogEntry, ToolCall,
    ToolCallContent, ToolCallId, ToolKind,
};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{ScrollDelta, point, px, size};

use super::{Fixture, Result};

const SCRIPT: &str = "assignment-review";
const PREVIEW: &str = "This is only the tool preview";
const TAIL: &str = "End of the actual assignment";

fn configured() -> EngineConfig {
    let id = ToolCallId::new(SCRIPT);
    let mut call = ToolCall::new(id.clone(), "Launch delegation", ToolKind::Delegate);
    call.content.push(ToolCallContent::Text {
        text: PREVIEW.into(),
    });
    let script = Script::new()
        .emit(Duration::ZERO, ThreadEvent::ToolCall(call))
        .ask_permission_with_details(
            Duration::ZERO,
            id,
            vec![PermissionOption {
                id: PermissionOptionId::new("allow"),
                label: "Allow".into(),
                kind: PermissionOptionKind::AllowOnce,
            }],
            PermissionDetails {
                kind: ToolKind::Delegate,
                ..Default::default()
            },
        );
    EngineConfig::default()
        .script_delay_factor(0.)
        .script(SCRIPT, script)
}

// DelegationRequested belongs to the engine and cannot be emitted by a driver.
fn attach_assignment(fixture: &mut Fixture, assignment: String) -> Result<()> {
    let delegation = DelegationRequest {
        tool_call: ToolCallId::new(SCRIPT),
        title: "Review the assignment".into(),
        assignment: Some(assignment.into_boxed_str()),
        selection: DelegationSelection {
            harness: Harness::Codex,
            model: "prepared".into(),
        },
        requested_mode: PermissionMode::Ask,
        ..Default::default()
    };
    fixture.update(|view, window, cx| -> Result<()> {
        let tab = view.active_tab().ok_or("missing delegation thread")?;
        let thread = tab.info.id.clone();
        let seq = tab.copy.borrow().last_seq().map_or(Seq::FIRST, Seq::next);
        view.apply_batch(
            vec![EngineEvent::Thread {
                thread,
                entry: ThreadLogEntry {
                    seq,
                    time_ms: 0,
                    event: ThreadEvent::DelegationRequested(delegation),
                },
            }],
            window,
            cx,
        );
        Ok(())
    })?
}

pub(super) fn check() -> Result<()> {
    front_card()?;
    attention()
}

fn front_card() -> Result<()> {
    // Every invisible character becomes a visible control in the review.
    let mut fixture =
        Fixture::with_config(configured(), size(px(1080.), px(760.)), ThemeMode::Light)?;
    fixture.start(SCRIPT, None)?;
    fixture.prompt("Review the prepared delegation")?;
    fixture.wait("the delegation permission", |view| {
        view.active_tab()
            .is_some_and(|tab| tab.copy.borrow().pending_count() == 1)
    })?;
    attach_assignment(
        &mut fixture,
        format!("Review {} {TAIL}", "\u{200b}".repeat(850)),
    )?;
    fixture.permission_ready()?;
    if !fixture.window(|window, _| {
        window.find("permission-allow").disabled() == Some(true)
            && window.try_find("delegation-assignment-preview").is_some()
    })? {
        return Err(
            "The front card offered Allow for the folded control-expanded assignment".into(),
        );
    }
    fixture.click("delegation-assignment-preview")?;
    fixture.permission_ready()?;
    let (disabled, expanded) = fixture.window(|window, _| {
        (
            window.find("permission-allow").disabled(),
            window.find("delegation-assignment-preview").expanded(),
        )
    })?;
    if disabled != Some(true) || expanded != Some(true) {
        return Err("Allow became live before the opened assignment was scrolled".into());
    }
    fixture.window(|window, cx| {
        window.scroll(
            "permission-review-scrollbox",
            ScrollDelta::Pixels(point(px(0.), px(-10_000.))),
            cx,
        );
    })?;
    fixture.permission_ready()?;
    if fixture.window(|window, _| window.find("permission-allow").disabled())? == Some(true) {
        return Err("Allow stayed off after the front card showed the expanded assignment".into());
    }
    Ok(())
}

fn attention() -> Result<()> {
    let assignment = format!(
        "{}\n{TAIL}\nRead the last line too.",
        "Review the first part.\n".repeat(24)
    );
    let mut fixture =
        Fixture::with_config(configured(), size(px(1080.), px(760.)), ThemeMode::Light)?;
    let thread = fixture.start(SCRIPT, None)?;
    fixture.prompt("Review the prepared delegation")?;
    fixture.wait("the delegation summary", |view| {
        view.delegation_summary(&thread)
            .is_some_and(|summary| !summary.pending_permissions.is_empty())
    })?;
    fixture.update(|view, _, cx| view.snapshot_evict(&thread, cx))?;
    fixture.click("needs-you")?;
    fixture.wait("the delegation review on Needs you", |view| {
        view.snapshot_attention_reviews_ready()
    })?;
    attach_assignment(&mut fixture, assignment)?;
    fixture.permission_ready()?;
    fixture.click("permission-expand-target")?;
    fixture.frame()?;
    if !fixture.window(|window, _| {
        window
            .find("permission-details")
            .label()
            .is_some_and(|text| {
                text.contains(TAIL)
                    && text.contains("Read the last line too.")
                    && !text.contains(PREVIEW)
            })
    })? {
        return Err("Needs you did not show the saved assignment beyond its tool preview".into());
    }
    Ok(())
}
