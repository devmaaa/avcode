//! Off-screen permission safety checks, with a scripted driver and a stepped clock.

use std::path::Path;
use std::time::Duration;

use avcode_engine::{EngineConfig, Script};
use avcode_events::{
    EngineEvent, PermissionOption, PermissionOptionId, PermissionOptionKind, ThreadEvent, ThreadId,
    ThreadSummary, ToolCall, ToolCallId, ToolKind,
};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{ClipboardItem, InputEvent as _, KeyDownEvent, Keystroke, Pixels, Size, px, size};

use super::{Fixture, Result};

mod assignment;
mod every_value;
mod exact_view;
mod grants;
mod history;
mod input;
mod pictures;
mod reads;
mod refusals;
mod sample;
mod unicode;
mod values;
mod versions;
mod withheld;

const SCRIPT: &str = "review-two-commands";
const TITLE: &str = "Read README\u{202e}";
const COMMAND: &str =
    "printf 'actual command' && printf 'copy the exact input and review its arguments'";

pub(super) const SCENES: &[&str] = &[
    "permission-review-settling",
    "permission-review-sending",
    "permission-review-resolved",
    "permission-review-long",
    "permission-review-expanded",
    "permission-review-attention",
    "permission-review-save-failed",
    "permission-review-draft-limit",
];

pub(super) fn check() -> Result<()> {
    every_value::check()?;
    grants::check()?;
    exact_view::check()?;
    pictures::check()?;
    sample::check()?;
    unicode::check()?;
    values::check()?;
    reads::check()?;
    refusals::check()?;
    held_key()?;
    double_click()?;
    attention_order()?;
    retry_save()?;
    draft_limit()?;
    input::check()?;
    withheld::check()?;
    versions::check()?;
    assignment::check()?;
    history::check()?;
    log::info!(
        "Permission, save retry and draft limit checks passed (5 cases, a withheld input, 4 full-input scenarios in 4 display configurations, and 8 stale controls)."
    );
    Ok(())
}

fn configured(two: bool, long: bool) -> EngineConfig {
    let kind = PermissionOptionKind::AllowOnce;
    let mut script = Script::new();
    let mut requests = Vec::new();
    for n in 0..if two { 2 } else { 1 } {
        let id = ToolCallId::new(format!("review-tool-{n}"));
        let mut call = ToolCall::new(id.clone(), TITLE, ToolKind::Execute);
        let command = match (long, n) {
            (true, _) => format!(
                "{}printf 'end'",
                "printf 'reading replay entries' &&\n".repeat(36)
            ),
            (_, 0) => COMMAND.to_owned(),
            _ => "printf 'second command'".into(),
        };
        call.raw_input = Some(serde_json::json!({ "command": command }).to_string());
        script = script.emit(Duration::ZERO, ThreadEvent::ToolCall(call));
        requests.push((
            id,
            vec![PermissionOption {
                id: PermissionOptionId::new("allow"),
                label: "Allow".into(),
                kind,
            }],
        ));
    }
    script = script.ask_permissions(Duration::ZERO, requests);
    EngineConfig::default()
        .script_delay_factor(0.)
        .script(SCRIPT, script)
}

fn open(fixture: &mut Fixture, count: usize) -> Result<ThreadId> {
    let id = fixture.start(SCRIPT, None)?;
    fixture.prompt("Review the prepared tool input")?;
    fixture.wait("permission cards", |view| {
        view.active_tab()
            .is_some_and(|tab| tab.decisions.order().len() == count)
            && !view.snapshot_permission_evidence_pending()
    })?;
    Ok(id)
}

fn fixture(two: bool) -> Result<Fixture> {
    Fixture::with_config(
        configured(two, false),
        size(px(1080.), px(760.)),
        ThemeMode::Dark,
    )
}

fn pending(fixture: &mut Fixture) -> usize {
    fixture.read(|view| {
        view.active_tab()
            .map_or(0, |tab| tab.copy.borrow().pending_count())
    })
}

fn held_key() -> Result<()> {
    let mut fixture = fixture(true)?;
    open(&mut fixture, 2)?;
    fixture.window(|window, cx| window.press("cmd-1", cx))?;
    fixture.frame()?;
    if pending(&mut fixture) != 2 {
        return Err("a shortcut answered a newly presented permission".into());
    }
    fixture.permission_ready()?;
    assert_target(&mut fixture)?;
    fixture.window(|window, cx| window.press("cmd-1", cx))?;
    fixture.wait("only the first permission answered", |view| {
        view.active_tab()
            .is_some_and(|tab| tab.copy.borrow().pending_count() == 1)
    })?;
    fixture.permission_ready()?;
    fixture.permission_ready()?;
    fixture.window(|window, cx| -> Result<()> {
        let event = KeyDownEvent {
            keystroke: Keystroke::parse("cmd-1")?,
            is_held: true,
            prefer_character_input: false,
        };
        window.dispatch_event(event.to_platform_input(), cx);
        Ok(())
    })??;
    fixture.frame()?;
    if pending(&mut fixture) != 1 {
        return Err("holding Command-1 answered the second permission".into());
    }
    fixture.window(|window, cx| window.press("cmd-1", cx))?;
    fixture.wait(
        "a new key press answered the second request",
        super::scenes::ended,
    )
}

fn double_click() -> Result<()> {
    let mut fixture = fixture(true)?;
    open(&mut fixture, 2)?;
    fixture.permission_ready()?;
    fixture.window(|window, cx| {
        window.click("permission-allow", cx);
        window.click("permission-allow", cx);
    })?;
    fixture.wait("first decision resolution", |view| {
        view.active_tab()
            .is_some_and(|tab| tab.copy.borrow().pending_count() == 1)
    })?;
    fixture.permission_ready()?;
    if pending(&mut fixture) != 1 {
        return Err("a double click answered the next request".into());
    }
    Ok(())
}

fn assert_target(fixture: &mut Fixture) -> Result<()> {
    if !fixture.window(|window, _| {
        window
            .find_all("permission-details")
            .iter()
            .any(|target| target.label().is_some_and(|label| label.contains(COMMAND)))
            && window
                .find_all("permission-harness-title")
                .iter()
                .any(|title| {
                    title
                        .label()
                        .is_some_and(|label| label.contains("⟨U+202E⟩"))
                })
    })? {
        return Err(
            "the permission card concealed the command or the title's direction control".into(),
        );
    }
    Ok(())
}

fn attention_order() -> Result<()> {
    let mut fixture = fixture(false)?;
    let first = open(&mut fixture, 1)?;
    let second = open(&mut fixture, 1)?;
    fixture.click("needs-you")?;
    fixture.wait("permission details read for Needs you", |view| {
        view.snapshot_attention_reviews_ready()
    })?;
    fixture.permission_ready()?;
    assert_target(&mut fixture)?;
    let second_card = fixture
        .read(|view| {
            view.delegation_summary(&second)
                .and_then(|summary| summary.pending_permissions.first())
                .map(|request| format!("answer-{second}-{}-allow", request.id.0))
        })
        .ok_or("second request")?;
    let before = fixture.window(|window, _| window.find(second_card.clone()).bounds())?;
    let mut summary = fixture
        .read(|view| view.delegation_summary(&first).cloned())
        .ok_or("first summary")?;
    summary.pending_permissions.clear();
    summary.activity = avcode_events::ThreadActivity::Idle;
    resolve_summary(&mut fixture, summary)?;
    fixture.frame()?;
    let during = fixture.window(|window, _| window.find(second_card.clone()).bounds())?;
    if during != before {
        return Err("resolving the first card moved another Allow button under the pointer".into());
    }
    fixture
        .cx
        .advance_clock(crate::view::permissions::SETTLING_TIME);
    fixture.frame()?;
    let (after, disabled) = fixture.window(|window, _| {
        let button = window.find(second_card);
        (button.bounds(), button.disabled())
    })?;
    if after == before || disabled != Some(true) {
        return Err("the resolved card did not release its space and settle the moved card".into());
    }
    Ok(())
}

fn resolve_summary(fixture: &mut Fixture, summary: ThreadSummary) -> Result<()> {
    fixture.update(|view, window, cx| {
        view.apply_batch(
            vec![EngineEvent::ThreadSummaryChanged { summary }],
            window,
            cx,
        );
    })
}

fn show_save_failure(fixture: &mut Fixture) -> Result<()> {
    let mut summary = fixture
        .read(|view| {
            view.active_tab()
                .and_then(|tab| view.delegation_summary(&tab.info.id))
                .cloned()
        })
        .ok_or("missing active thread summary")?;
    summary.activity = avcode_events::ThreadActivity::Failed;
    summary.pending_permissions.clear();
    let thread = summary.info.id.clone();
    fixture.update(|view, window, cx| {
        view.apply_batch(
            vec![
                EngineEvent::ThreadSaveFailed {
                    thread,
                    reason: "Couldn’t save this turn.".into(),
                },
                EngineEvent::ThreadSummaryChanged { summary },
            ],
            window,
            cx,
        );
    })?;
    fixture.permission_ready()
}

fn retry_save() -> Result<()> {
    let mut fixture = fixture(false)?;
    open(&mut fixture, 1)?;
    show_save_failure(&mut fixture)?;
    fixture.click("retry-thread-save")?;
    if !fixture.read(|view| {
        view.active_tab()
            .is_some_and(|tab| tab.ready() && !tab.running())
    }) {
        return Err("retrying the interrupted save did not enable a new turn".into());
    }
    Ok(())
}

fn paste_oversized(fixture: &mut Fixture) -> Result<()> {
    fixture.window(|window, cx| {
        window.input("Keep this draft", cx);
        let oversized = "x".repeat(crate::composer::drafts::MAX_DRAFT_BYTES);
        cx.write_to_clipboard(ClipboardItem::new_string(oversized));
        window.press("cmd-v", cx);
    })?;
    fixture.frame()?;
    Ok(())
}

fn draft_limit() -> Result<()> {
    let mut fixture = fixture(false)?;
    fixture.start(SCRIPT, None)?;
    paste_oversized(&mut fixture)?;
    if !fixture.read(|view| {
        view.active_tab()
            .is_some_and(|tab| tab.draft.as_ref() == "Keep this draft" && tab.draft_limit_notice)
    }) {
        return Err(
            "oversized paste did not preserve the previous draft and show the limit notice".into(),
        );
    }
    Ok(())
}

pub(super) fn captures(
    requested: &str,
    modes: &[(&str, ThemeMode)],
    dimensions: Size<Pixels>,
    output: &Path,
    label: &str,
) -> Result<bool> {
    if requested == "permission-unicode-performance" {
        unicode::measure(dimensions)?;
        return Ok(true);
    }
    if requested == "permission-unicode" {
        unicode::captures(modes, dimensions, output, label)?;
        return Ok(true);
    }
    if input::captures(requested, modes, dimensions, output, label)? {
        return Ok(true);
    }
    if requested != "permission-review" && !SCENES.contains(&requested) {
        return Ok(false);
    }
    for &scene in SCENES
        .iter()
        .filter(|&&scene| requested == "permission-review" || scene == requested)
    {
        for &(theme, mode) in modes {
            let path = output.join(format!("{scene}-{theme}-{label}.png"));
            let mut fixture = prepared_scene(scene, dimensions, mode)?;
            fixture.capture(&path)?;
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
    if let Some(scene) = scene.strip_prefix("permission-full-input-") {
        return input::prepared_scene(scene, dimensions, mode);
    }
    let mut fixture = Fixture::with_config(
        configured(
            true,
            matches!(
                scene,
                "permission-review-long" | "permission-review-expanded"
            ),
        ),
        dimensions,
        mode,
    )?;
    if scene == "permission-review-draft-limit" {
        fixture.start(SCRIPT, None)?;
    } else {
        open(&mut fixture, 2)?;
    }
    scene_state(scene, &mut fixture)?;
    Ok(fixture)
}

pub(super) fn input_scenes() -> impl Iterator<Item = String> {
    input::SCENES
        .iter()
        .map(|name| format!("permission-full-input-{name}"))
}

fn scene_state(scene: &str, fixture: &mut Fixture) -> Result<()> {
    match scene {
        "permission-review-sending" => {
            fixture.permission_ready()?;
            fixture.window(|window, cx| {
                window.click("permission-allow", cx);
                window.simulate_next_frame(cx);
                window.draw(cx).clear(cx);
            })?;
        }
        "permission-review-resolved" => {
            fixture.permission_ready()?;
            fixture.click("permission-allow")?;
            fixture.wait("permission resolved", |view| {
                view.active_tab()
                    .is_some_and(|tab| tab.copy.borrow().pending_count() == 1)
            })?;
        }
        "permission-review-expanded" => {
            fixture.click("permission-expand-target")?;
            fixture.permission_ready()?;
        }
        // The one picture of a request inside its settling time.
        "permission-review-settling" => {
            fixture.frame()?;
        }
        "permission-review-attention" => {
            fixture.click("needs-you")?;
            fixture.wait("permission details read for Needs you", |view| {
                view.snapshot_attention_reviews_ready()
            })?;
            fixture.permission_ready()?;
        }
        "permission-review-save-failed" => show_save_failure(fixture)?,
        "permission-review-draft-limit" => paste_oversized(fixture)?,
        _ => fixture.permission_ready()?,
    }
    Ok(())
}
