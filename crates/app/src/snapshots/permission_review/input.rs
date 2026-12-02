//! Prepared permission requests with information beyond their typed targets.

use std::{path::Path, time::Duration};

use avcode_engine::{EngineConfig, PermissionDetails, Script};
use avcode_events::{
    Location, PermissionOption, PermissionOptionId, PermissionOptionKind, PermissionTarget,
    ThreadEvent, ToolCall, ToolCallId, ToolKind,
};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Pixels, ScrollDelta, Size, point, px, size};
use serde_json::json;

use super::{Fixture, Result};

const SCRIPT: &str = "permission-full-input";
const HOST: &str = "reports.example.test";
const PATH: &str = "reports/monthly.csv";
const COMMAND: &str = "printf 'checking replay'";
pub(super) const SCENES: &[&str] = &[
    "network",
    "sandbox",
    "write",
    "arguments",
    "network-expanded",
    "network-attention",
];
const ENTRIES: &[(&str, &str, &[&str])] = &[
    ("network", HOST, &["report-start", "report-end"]),
    (
        "sandbox",
        COMMAND,
        &[
            "dangerouslyDisableSandbox",
            "true",
            "run_in_background",
            "timeout",
        ],
    ),
    ("write", PATH, &["content", "North,12", "⟨U+200B⟩"]),
    ("arguments", PATH, &["arguments", "showTotals"]),
];

fn configured(scene: &str) -> EngineConfig {
    let (kind, target, raw) = match scene {
        "network" | "network-expanded" => (
            ToolKind::Execute,
            PermissionTarget::NetworkHost { host: HOST.into() },
            json!({ "command": if scene == "network-expanded" { network_command().repeat(6) } else { network_command() } }),
        ),
        "sandbox" => (
            ToolKind::Execute,
            PermissionTarget::CommandLine {
                command: COMMAND.into(),
            },
            json!({
                "command": COMMAND,
                "dangerouslyDisableSandbox": true,
                "run_in_background": false,
                "timeout": 20000,
                "description": "Checks replay entries and compares their saved summaries. ".repeat(18),
            }),
        ),
        "write" => (
            ToolKind::Edit,
            PermissionTarget::Path { path: PATH.into() },
            json!({ "file_path": PATH, "content": "Region,Total\nNorth,12\u{200b}\nSouth,18\n" }),
        ),
        _ => (
            ToolKind::Other,
            PermissionTarget::Path { path: PATH.into() },
            json!({ "location": PATH, "arguments": { "groupBy": "month", "showTotals": true } }),
        ),
    };
    let id = ToolCallId::new(SCRIPT);
    let mut call = ToolCall::new(id.clone(), "Review the replay report", kind);
    call.raw_input = Some(raw.to_string());
    if let PermissionTarget::Path { path } = &target {
        call.locations.push(Location {
            path: path.clone(),
            line: None,
        });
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
                kind,
                target: Some(target),
                ..Default::default()
            },
        );
    EngineConfig::default()
        .script_delay_factor(0.)
        .script(SCRIPT, script)
}

fn network_command() -> String {
    format!(
        "printf 'report-start' && {} && printf 'report-end'",
        (1..18)
            .map(|row| format!("printf 'checking report entry {row:02}'"))
            .collect::<Vec<_>>()
            .join(" && ")
    )
}

fn opened(scene: &str, dimensions: Size<Pixels>, mode: ThemeMode) -> Result<Fixture> {
    let mut fixture = Fixture::with_config(configured(scene), dimensions, mode)?;
    fixture.start(SCRIPT, None)?;
    fixture.prompt("Check the replay report before proceeding.")?;
    fixture.wait("permission card with typed target", |view| {
        view.active_tab()
            .is_some_and(|tab| tab.copy.borrow().pending_count() == 1)
    })?;
    fixture.permission_ready()?;
    Ok(fixture)
}

fn attention(fixture: &mut Fixture) -> Result<()> {
    fixture.click("needs-you")?;
    fixture.wait("the full input on Needs you", |view| {
        view.snapshot_attention_reviews_ready()
    })?;
    fixture.permission_ready()
}

pub(super) fn check() -> Result<()> {
    for dimensions in [size(px(670.), px(440.)), size(px(1080.), px(760.))] {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            for &entry in ENTRIES {
                check_entry(entry, dimensions, mode)?;
            }
        }
    }
    Ok(())
}

fn check_entry(
    (scene, target, fragments): (&str, &str, &[&str]),
    dimensions: Size<Pixels>,
    mode: ThemeMode,
) -> Result<()> {
    let mut fixture = opened(scene, dimensions, mode)?;
    assert_input(&mut fixture, target, fragments)?;
    fixture.window(|window, _| {
        let full = window.find("permission-full-input");
        if window.find("permission-details").bounds().top() >= full.bounds().top() {
            return Err("the typed target did not come first");
        }
        for id in ["permission-allow", "permission-reject", "stop"] {
            let button = window.find(id);
            if !button.visible() || button.bounds().bottom() > window.viewport_size().height {
                return Err("the full input pushed a decision or Stop button off-screen");
            }
        }
        Ok(())
    })??;
    // The long command fits the card whole in a tall window; in a short one
    // it shows one line and opens in full.
    let folded = fixture.window(|window, _| {
        window
            .try_find("permission-expand-target")
            .is_some_and(|button| button.visible())
    })?;
    if scene == "network" && folded {
        fixture.click("permission-expand-target")?;
        fixture.frame()?;
        assert_input(&mut fixture, target, &[&network_command()])?;
        if dimensions.height == px(440.) {
            scroll_full_input(&mut fixture)?;
        }
    }
    attention(&mut fixture)?;
    assert_input(&mut fixture, target, fragments)
}

fn scroll_full_input(fixture: &mut Fixture) -> Result<()> {
    let input = "permission-full-input";
    let start = fixture.window(|window, _| window.find(input).bounds().top())?;
    fixture.window(|window, cx| window.press("cmd-shift-a", cx))?;
    let mut scrolled = start;
    for _ in 0..12 {
        fixture.window(|window, cx| window.press("tab", cx))?;
        fixture.frame()?;
        fixture.window(|window, cx| window.press("pagedown", cx))?;
        fixture.frame()?;
        scrolled = fixture.window(|window, _| window.find(input).bounds().top())?;
        if scrolled < start {
            break;
        }
    }
    if scrolled >= start {
        return Err("the keyboard did not reach or scroll the expanded permission input".into());
    }
    fixture.window(|window, cx| {
        window.scroll(
            "permission-review-scrollbox",
            ScrollDelta::Pixels(point(px(0.), px(100.))),
            cx,
        );
    })?;
    fixture.frame()?;
    if fixture.window(|window, _| window.find(input).bounds().top())? <= scrolled {
        return Err("the pointer did not scroll the expanded permission input".into());
    }
    Ok(())
}

fn assert_input(fixture: &mut Fixture, target: &str, fragments: &[&str]) -> Result<()> {
    let (typed, raw) = fixture.window(|window, _| {
        let typed = window.find("permission-details").label().map(str::to_owned);
        let raw = window
            .find("permission-full-input")
            .label()
            .map(str::to_owned);
        (typed, raw)
    })?;
    if typed.as_deref() != Some(target)
        || !raw
            .as_ref()
            .is_some_and(|input| fragments.iter().all(|fragment| input.contains(fragment)))
    {
        return Err(format!("expected target {target:?} and input containing {fragments:?}, saw {typed:?} and {raw:?}").into());
    }
    Ok(())
}

pub(super) fn captures(
    requested: &str,
    modes: &[(&str, ThemeMode)],
    dimensions: Size<Pixels>,
    output: &Path,
    suffix: &str,
) -> Result<bool> {
    let requested = requested
        .strip_prefix(SCRIPT)
        .and_then(|scene| scene.strip_prefix('-'));
    if requested.is_none_or(|scene| scene != "all" && !SCENES.contains(&scene)) {
        return Ok(false);
    }
    for &scene in SCENES
        .iter()
        .filter(|&&scene| requested == Some("all") || requested == Some(scene))
    {
        for &(label, mode) in modes {
            let mut fixture = prepared_scene(scene, dimensions, mode)?;
            let path = output.join(format!("{SCRIPT}-{scene}-{label}-{suffix}.png"));
            fixture.save(&path)?;
            log::info!("saved {}", path.display());
        }
    }
    Ok(true)
}

pub(super) fn prepared_scene(
    scene: &str,
    dimensions: Size<Pixels>,
    mode: ThemeMode,
) -> Result<Fixture> {
    let mut fixture = opened(
        if scene == "network-attention" {
            "network"
        } else {
            scene
        },
        dimensions,
        mode,
    )?;
    match scene {
        "network-expanded" => fixture.click("permission-expand-target")?,
        "network-attention" => attention(&mut fixture)?,
        _ => {}
    }
    Ok(fixture)
}
