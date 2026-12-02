//! A delegated launch must show the assignment as recorded, including expanded controls.

use avcode_engine::{EngineConfig, Script, ScriptDelegation, ScriptDelegationMatch, ScriptTool};
use avcode_events::{Delegate, DelegationCall, Harness, PermissionMode};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{ScrollDelta, point, px, size};

use super::{Fixture, Result};

const SCRIPT: &str = "assignment-review";
const TAIL: &str = "End of the actual assignment";

fn configured(assignment: String) -> EngineConfig {
    let script = Script::new()
        .delegation(ScriptDelegation::Submit {
            bind: SCRIPT.into(),
            tool: ScriptTool::Call(DelegationCall::Delegate(Delegate {
                client_request_id: SCRIPT.into(),
                task: assignment,
                title: Some("Review the assignment".into()),
                harness: Some(Harness::Codex),
                model: Some("prepared".into()),
                permission_mode: Some(PermissionMode::Ask),
            })),
        })
        .delegation(ScriptDelegation::Branch {
            bind: SCRIPT.into(),
            outcome: ScriptDelegationMatch::Success,
            matched: Vec::new(),
            otherwise: Vec::new(),
        });
    EngineConfig::default()
        .script_delay_factor(0.)
        .script(SCRIPT, script)
        .delegation_script(Harness::Codex, "prepared", Script::new())
}

pub(super) fn check() -> Result<()> {
    front_card()?;
    attention()
}

fn front_card() -> Result<()> {
    // Every invisible character becomes a visible control in the review.
    let config = configured(format!("Review {} {TAIL}", "\u{200b}".repeat(850)));
    let mut fixture = Fixture::with_config(config, size(px(1080.), px(760.)), ThemeMode::Light)?;
    fixture.start(SCRIPT, None)?;
    fixture.prompt("Review the prepared delegation")?;
    fixture.wait("the delegation permission", |view| {
        view.active_tab()
            .is_some_and(|tab| tab.copy.borrow().pending_count() == 1)
    })?;
    fixture.wait("the saved delegated assignment", |view| {
        view.active_tab().is_some_and(|tab| {
            tab.decisions.order().iter().any(|id| {
                matches!(id, crate::thread::questions::DecisionId::Permission(id)
                    if tab.permission_evidence_version(id).is_some())
            })
        })
    })?;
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
    let mut fixture = Fixture::with_config(
        configured(assignment),
        size(px(1080.), px(760.)),
        ThemeMode::Light,
    )?;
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
    fixture.permission_ready()?;
    fixture.click("permission-expand-target")?;
    fixture.frame()?;
    if !fixture.window(|window, _| {
        window
            .find("permission-details")
            .label()
            .is_some_and(|text| text.contains(TAIL) && text.contains("Read the last line too."))
    })? {
        return Err("Needs you did not show the saved assignment beyond its tool preview".into());
    }
    Ok(())
}
