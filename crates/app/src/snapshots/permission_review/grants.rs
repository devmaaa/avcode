//! The checker's two grants: Allow in thread for one command in two folders
//! whose names differ only in a character no font on this machine draws.
//! On the native timeline's card, the Decision Deck and Needs you, the
//! grant's line must differ in pixels as drawn and with the card's exact
//! spelling open, and must name each character by its code point.

use std::time::Duration;

use avcode_engine::{EngineConfig, PermissionDetails, Script};
use avcode_events::{
    NativeSubagentItem, PermissionOption, PermissionOptionId, PermissionOptionKind,
    PermissionTarget, SubagentStatus, ThreadEvent, ToolCall, ToolCallId, ToolKind,
};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size};

use super::sample::{Picture, compare, crop};
use super::{Fixture, Result};
use crate::composer::reviewed_value;
use crate::thread::questions::DecisionId;

const SCRIPT: &str = "two-grants";
const AGENT: &str = "two-grants-agent";
const FOLDERS: [&str; 2] = ["/prepared/sign-\u{13460}", "/prepared/sign-\u{13461}"];
const MARKERS: [&str; 2] = ["⟨U+13460⟩", "⟨U+13461⟩"];
const SURFACES: [&str; 3] = ["deck", "needs-you", "native"];

pub(super) fn check() -> Result<()> {
    let mut pictures: Vec<Vec<Line>> = Vec::new();
    for folder in FOLDERS {
        pictures.push(grant(folder)?);
    }
    let mut seen = Vec::new();
    for (index, surface) in SURFACES.into_iter().enumerate() {
        let (a, b) = (&pictures[0][index], &pictures[1][index]);
        let drawn = compare(&a.drawn.0, &b.drawn.0);
        let exact = compare(&a.exact.0, &b.exact.0);
        if drawn.1 < 4 || exact.1 < 4 {
            return Err(format!(
                "the two grants look alike on {surface}: drawn {drawn:?}, exact {exact:?} \
                 (differing pixels, longest run)"
            )
            .into());
        }
        for (line, marker) in [(a, MARKERS[0]), (b, MARKERS[1])] {
            let expected = format!(
                "Allow exact command “git status” in this thread in folder “/prepared/sign-{marker}”"
            );
            if line.drawn.1 != expected || line.exact.1 != expected {
                return Err(format!(
                    "on {surface} the grant read {:?} as drawn and {:?} exactly, not {expected:?}",
                    line.drawn.1, line.exact.1
                )
                .into());
            }
        }
        seen.push(format!("{surface} {drawn:?}/{exact:?}"));
    }
    log::info!(
        "Two grants in folders that differ by a character without a glyph differ as drawn \
         and in the exact spelling, and name it by code point: {}.",
        seen.join(", ")
    );
    Ok(())
}

/// The grant's line on one surface, as drawn and with Exact open: its
/// picture and the text the reviewed-value drawing gave it.
struct Line {
    drawn: (Picture, String),
    exact: (Picture, String),
}

/// The grant's line on each surface, as drawn and with Exact open.
fn grant(folder: &str) -> Result<Vec<Line>> {
    let mut fixture = prepared(folder)?;
    let thread = fixture
        .read(|view| view.active_tab().map(|tab| tab.info.id.clone()))
        .ok_or("no prepared thread")?;
    let mut pictures = Vec::new();
    for surface in SURFACES {
        match surface {
            "needs-you" => {
                fixture.click("needs-you")?;
                fixture.wait("Needs you reviews", |view| {
                    view.snapshot_attention_reviews_ready()
                })?;
            }
            "native" => {
                fixture.update(|view, window, cx| view.select_thread(&thread, window, cx))?;
                fixture.frame()?;
                fixture.update(|view, window, cx| {
                    view.open_native(&thread, AGENT, None, window, cx);
                })?;
            }
            _ => {}
        }
        fixture.frame()?;
        fixture.permission_ready()?;
        let drawn = line(&mut fixture)?;
        if fixture.window(|window, _| window.try_find("permission-exact").is_some())? {
            fixture.click("permission-exact")?;
            fixture.frame()?;
        }
        let exact = line(&mut fixture)?;
        // Close it again: the next surface starts as drawn.
        if fixture.window(|window, _| window.try_find("permission-exact").is_some())? {
            fixture.click("permission-exact")?;
            fixture.frame()?;
        }
        pictures.push(Line { drawn, exact });
    }
    Ok(pictures)
}

/// The grant line's picture and the text the reviewed-value drawing gave
/// it (empty when it did not draw it).
fn line(fixture: &mut Fixture) -> Result<(Picture, String)> {
    reviewed_value::record();
    fixture.window(|window, _| window.refresh())?;
    fixture.frame()?;
    let scope = reviewed_value::take()
        .into_iter()
        .map(|(text, ..)| text)
        .find(|text| text.starts_with("Allow exact command"))
        .unwrap_or_default();
    let bounds = fixture.window(|window, _| window.find("permission-grant-scope").bounds())?;
    Ok((crop(fixture, bounds, (0., 0., 0., 0.))?, scope))
}

fn prepared(folder: &str) -> Result<Fixture> {
    let id = ToolCallId::new("two-grants-call");
    let mut call = ToolCall::new(id.clone(), "Check the status", ToolKind::Execute);
    call.raw_input = Some(r#"{"command":"git status"}"#.into());
    let options = [
        ("allow", PermissionOptionKind::AllowOnce),
        ("allow-thread", PermissionOptionKind::AllowAlways),
        ("refuse", PermissionOptionKind::RejectOnce),
    ]
    .into_iter()
    .map(|(id, kind)| PermissionOption {
        id: PermissionOptionId::new(id),
        label: id.into(),
        kind,
    })
    .collect();
    let grant = serde_json::json!(["codex-command", folder, "git status"]).to_string();
    let script = Script::new()
        .emit(
            Duration::ZERO,
            ThreadEvent::ToolCall(ToolCall::new(
                ToolCallId::new(AGENT),
                "Check the folder",
                ToolKind::Other,
            )),
        )
        .emit(
            Duration::ZERO,
            ThreadEvent::Subagent {
                id: AGENT.into(),
                title: Some("Check the folder".into()),
                status: SubagentStatus::Started,
                parent: None,
                tool_call: Some(ToolCallId::new(AGENT)),
            },
        )
        .emit(
            Duration::ZERO,
            ThreadEvent::NativeSubagentEntry {
                owning_turn_start: None,
                id: AGENT.into(),
                item: NativeSubagentItem::ToolCall(call),
            },
        )
        .ask_permission_with_details(
            Duration::ZERO,
            id,
            options,
            PermissionDetails {
                kind: ToolKind::Execute,
                subagent: Some(AGENT.into()),
                target: Some(PermissionTarget::CommandLine {
                    command: "git status".into(),
                }),
                grant: Some(grant),
                ..PermissionDetails::default()
            },
        );
    let config = EngineConfig::default()
        .script_delay_factor(0.)
        .script(SCRIPT, script);
    let mut fixture = Fixture::with_config(config, size(px(1080.), px(900.)), ThemeMode::Light)?;
    fixture.start(SCRIPT, None)?;
    fixture.prompt("Check the prepared grant.")?;
    fixture.wait("the prepared grant", |view| {
        view.active_tab().is_some_and(|tab| {
            matches!(
                tab.decisions.order().first(),
                Some(DecisionId::Permission(_))
            )
        })
    })?;
    fixture.permission_ready()?;
    Ok(fixture)
}
