//! Exercise the visible bounds and inner review scroller on their own.

use std::time::Duration;

use avcode_engine::{EngineConfig, PermissionDetails, Script};
use avcode_events::{
    Command, PermissionOption, PermissionOptionId, PermissionOptionKind, PermissionOutcome,
    ThreadEvent, ToolCall, ToolCallId, ToolKind,
};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::*;

use super::{press, waiting};
use crate::snapshots::{Fixture, Result};

pub(super) fn outside_thread_area() -> Result<()> {
    let (mut fixture, id) = whole_short_request()?;
    if !fixture.read(crate::view::WorkspaceView::snapshot_clip_front) {
        return Err("the whole short request was not measured".into());
    }
    fixture.frame()?;
    if fixture.window(|window, _| window.find("permission-strip-short-allow").disabled())?
        != Some(true)
    {
        return Err(
            "the whole request outside the measured area drew an enabled Allow button".into(),
        );
    }
    press(&mut fixture, &["cmd-3"])?;
    if !fixture.read(|view| view.snapshot_permission_sent(&id)) {
        return Err("the settled card outside the thread area could not be refused".into());
    }
    Ok(())
}

pub(super) fn the_send_guard_rechecks_the_area() -> Result<()> {
    let (mut fixture, id) = whole_short_request()?;
    let (command, presented) = fixture
        .read(|view| view.snapshot_permission_command(PermissionOptionKind::AllowOnce))
        .ok_or("no allowing command")?;
    if !fixture.update(|view, window, cx| {
        if !view.snapshot_clip_front() {
            return false;
        }
        view.answer_permission(command, presented, window, cx);
        true
    })? {
        return Err("the whole short request was not measured".into());
    }
    if fixture.read(|view| view.snapshot_permission_sent(&id)) {
        return Err(
            "the send guard allowed the last paint after clipping the measured area".into(),
        );
    }
    Ok(())
}

fn whole_short_request() -> Result<(Fixture, avcode_events::PermissionId)> {
    let mut fixture = Fixture::new(
        "permission",
        0.,
        size(px(1080.), px(760.)),
        ThemeMode::Light,
    )?;
    waiting(&mut fixture)?;
    let id = super::add_request(&mut fixture, "short", "ls")?;
    fixture.click("permission-next")?;
    fixture.permission_ready()?;
    if fixture.window(|window, _| window.find("permission-strip-short-allow").disabled())?
        == Some(true)
    {
        return Err("the short, whole request was not initially allowed".into());
    }
    Ok((fixture, id))
}

pub(super) fn the_minimum_window_keeps_short_requests_whole() -> Result<()> {
    for width in [670., 1080.] {
        let mut fixture = Fixture::new(
            "permission",
            0.,
            size(px(width), px(440.)),
            ThemeMode::Light,
        )?;
        waiting(&mut fixture)?;
        let id = super::add_request(&mut fixture, "short", "ls")?;
        fixture.click("permission-next")?;
        fixture.permission_ready()?;
        let (card, thread) = fixture.window(|window, _| {
            (
                window.find("permission-decision").bounds(),
                window.find("conversation").bounds(),
            )
        })?;
        if card.top() < thread.top() {
            return Err(format!("a short request covered the title row at width {width}").into());
        }
        press(&mut fixture, &["cmd-1"])?;
        if !fixture.read(|view| view.snapshot_permission_sent(&id)) {
            return Err(
                format!("a settled short request could not be allowed at width {width}").into(),
            );
        }
    }
    Ok(())
}

pub(super) fn configured() -> EngineConfig {
    configured_lines(55)
}

pub(super) fn configured_lines(lines: usize) -> EngineConfig {
    tool_config(lines, None)
}

pub(super) fn tool_config(lines: usize, grant: Option<&str>) -> EngineConfig {
    let id = ToolCallId::new("scroll-review");
    let mut call = ToolCall::new(id.clone(), "Review the report", ToolKind::Execute);
    let command = (0..lines)
        .map(|line| format!("printf 'report line {line:02}'"))
        .collect::<Vec<_>>()
        .join("\n");
    call.raw_input = Some(serde_json::json!({ "command": command }).to_string());
    let mut options = vec![PermissionOption {
        id: PermissionOptionId::new("allow"),
        label: "Allow once".into(),
        kind: PermissionOptionKind::AllowOnce,
    }];
    if grant.is_some() {
        options.push(PermissionOption {
            id: PermissionOptionId::new("always"),
            label: "Allow in thread".into(),
            kind: PermissionOptionKind::AllowAlways,
        });
    }
    let script = Script::new()
        .emit(Duration::ZERO, ThreadEvent::ToolCall(call))
        .ask_permission_with_details(
            Duration::ZERO,
            id,
            options,
            PermissionDetails {
                kind: ToolKind::Execute,
                grant: grant.map(str::to_owned),
                ..Default::default()
            },
        );
    EngineConfig::default()
        .script_delay_factor(0.)
        .script("scroll-review", script)
}

pub(super) fn attention_scroll() -> Result<()> {
    let mut fixture =
        Fixture::with_config(configured(), size(px(1080.), px(760.)), ThemeMode::Light)?;
    let thread = fixture.start("scroll-review", None)?;
    waiting(&mut fixture)?;
    let id = fixture
        .read(|view| {
            Some(
                view.delegation_summary(&thread)?
                    .pending_permissions
                    .first()?
                    .id
                    .clone(),
            )
        })
        .ok_or("no permission summary for Needs you")?;
    fixture.click("needs-you")?;
    fixture.wait("permission details on Needs you", |view| {
        view.snapshot_attention_reviews_ready()
    })?;
    fixture.click("permission-expand-target")?;
    fixture.permission_ready()?;
    let button = format!("answer-{thread}-{}-allow", id.0);
    fixture.click(button.clone())?;
    if fixture.read(|view| view.snapshot_permission_sent(&id)) {
        return Err("Needs you allowed the open review before it was scrolled".into());
    }
    fixture.window(|window, cx| {
        window.scroll(
            "permission-review-scrollbox",
            ScrollDelta::Pixels(point(px(0.), px(-10_000.))),
            cx,
        );
    })?;
    fixture.permission_ready()?;
    fixture.click(button)?;
    if !fixture.read(|view| view.snapshot_permission_sent(&id)) {
        return Err("Needs you did not allow an opened review scrolled to the end".into());
    }
    Ok(())
}

pub(in crate::snapshots) fn choice_id(
    fixture: &mut Fixture,
    kind: PermissionOptionKind,
) -> Option<String> {
    fixture.read(|view| {
        let (
            Command::AnswerPermission {
                outcome: PermissionOutcome::Selected { option },
                ..
            },
            _,
        ) = view.snapshot_permission_command(kind)?
        else {
            return None;
        };
        Some(format!("permission-{}", option.0))
    })
}

pub(in crate::snapshots) fn read_to_allow(fixture: &mut Fixture, allow: &str) -> Result<()> {
    let disabled = |fixture: &mut Fixture| {
        fixture.window(|window, _| {
            window
                .try_find(allow.to_owned())
                .is_some_and(|node| node.disabled() == Some(true))
        })
    };
    if disabled(fixture)? {
        let toggle = fixture.window(|window, _| {
            ["permission-expand-target", "delegation-assignment-preview"]
                .into_iter()
                .find(|id| {
                    window
                        .try_find(*id)
                        .is_some_and(|node| node.visible() && node.expanded() != Some(true))
                })
        })?;
        if let Some(toggle) = toggle {
            fixture.click(toggle)?;
            fixture.permission_ready()?;
        }
        if disabled(fixture)? {
            fixture.window(|window, cx| {
                if window
                    .try_find("permission-review-scrollbox")
                    .is_some_and(|node| node.visible())
                {
                    window.scroll(
                        "permission-review-scrollbox",
                        ScrollDelta::Pixels(point(px(0.), px(-100_000.))),
                        cx,
                    );
                }
            })?;
            fixture.permission_ready()?;
        }
    }
    if disabled(fixture)? {
        return Err(format!("{allow} stayed disabled after the full review").into());
    }
    Ok(())
}
