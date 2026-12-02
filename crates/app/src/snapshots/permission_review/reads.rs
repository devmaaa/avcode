//! Waiting evidence is loaded for the deck's front card and the visible page.

use std::time::Duration;

use avcode_engine::{EngineConfig, Script};
use avcode_events::{
    EngineEvent, PermissionOption, PermissionOptionId, PermissionOptionKind, ThreadEvent, ToolCall,
    ToolCallId, ToolKind,
};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{ScrollDelta, point, px, size};

use super::{Fixture, Result};

pub(super) fn check() -> Result<()> {
    const SCRIPT: &str = "permission-read-viewport";
    const REQUESTS: usize = 24;
    let mut script = Script::new();
    let mut requests = Vec::new();
    for n in 0..REQUESTS {
        let id = ToolCallId::new(format!("tool-{n}"));
        let mut tool = ToolCall::new(id.clone(), "Run command", ToolKind::Execute);
        tool.raw_input = Some(format!(r#"{{"command":"printf decision-{n}"}}"#));
        script = script.emit(Duration::ZERO, ThreadEvent::ToolCall(tool));
        requests.push((
            id,
            vec![PermissionOption {
                id: PermissionOptionId::new("reject"),
                label: "Reject".into(),
                kind: PermissionOptionKind::RejectOnce,
            }],
        ));
    }
    let config = EngineConfig::default()
        .script_delay_factor(0.)
        .script(SCRIPT, script.ask_permissions(Duration::ZERO, requests));
    let mut fixture = Fixture::with_config(config, size(px(1080.), px(440.)), ThemeMode::Light)?;
    let thread = fixture.start(SCRIPT, None)?;
    fixture.prompt("Keep these decisions waiting")?;
    fixture.wait("the deck's front evidence is loaded", |view| {
        view.active_tab().is_some_and(|tab| {
            tab.decisions.order().len() == REQUESTS && !view.snapshot_permission_evidence_pending()
        })
    })?;
    let ids = fixture
        .read(|view| {
            view.delegation_summary(&thread).map(|summary| {
                summary
                    .pending_permissions
                    .iter()
                    .map(|pending| pending.id.clone())
                    .collect::<Vec<_>>()
            })
        })
        .ok_or("the waiting permissions")?;
    fixture.update(|view, window, cx| {
        view.snapshot_engine_event(EngineEvent::ThreadStreamLagged, window, cx)
    })?;
    fixture.wait(
        "the deck recovered just the shown evidence after lag",
        |view| {
            view.active_tab()
                .is_some_and(|tab| tab.permission_read_finished(&ids[0]))
        },
    )?;
    if fixture.read(|view| {
        view.active_tab()
            .is_some_and(|tab| ids[1..].iter().any(|id| tab.permission_read_finished(id)))
    }) {
        return Err("the deck read evidence for a card behind its front card".into());
    }

    fixture.click("needs-you")?;
    fixture.wait("the first visible Needs you cards", |view| {
        view.snapshot_attention_reviews_ready()
    })?;
    if fixture.read(|view| {
        view.active_tab()
            .is_some_and(|tab| tab.permission_read_finished(&ids[REQUESTS - 1]))
    }) {
        return Err("Needs you read the last card before it reached the viewport".into());
    }
    fixture.window(|window, cx| {
        window.scroll(
            "attention-requests",
            ScrollDelta::Pixels(point(px(0.), px(-32_000.))),
            cx,
        );
    })?;
    fixture.wait(
        "the last Needs you card after scrolling it into view",
        |view| {
            view.active_tab()
                .is_some_and(|tab| tab.permission_read_finished(&ids[REQUESTS - 1]))
        },
    )?;
    log::info!(
        "Waiting evidence reads passed with 24 decisions across lag and viewport scrolling."
    );
    Ok(())
}
