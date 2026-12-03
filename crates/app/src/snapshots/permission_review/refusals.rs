//! Allow-only requests can be refused before their allowing controls settle.

use gpui_kit::test::TestWindowExt as _;

use super::{Result, fixture, open};

pub(super) fn check() -> Result<()> {
    for attention in [false, true] {
        let mut fixture = fixture(true)?;
        let thread = open(&mut fixture, 2)?;
        let requests = fixture
            .read(|view| {
                view.delegation_summary(&thread)
                    .map(|summary| summary.pending_permissions.clone())
            })
            .ok_or("missing permission summaries")?;
        let [first, second] = requests.as_slice() else {
            return Err("expected two independent permission requests".into());
        };
        let refusal = first
            .options
            .iter()
            .find(|option| option.kind == avcode_events::PermissionOptionKind::RejectOnce)
            .ok_or("allow-only request has no refusal")?;
        let (allow, refuse) = if attention {
            fixture.click("needs-you")?;
            fixture.frame()?;
            (
                format!("answer-{thread}-{}-allow", first.id.0),
                format!("answer-{thread}-{}-{}", first.id.0, refusal.id.0),
            )
        } else {
            (
                "permission-allow".into(),
                format!("permission-{}", refusal.id.0),
            )
        };
        if !fixture.window(|window, _| {
            window
                .try_find(allow)
                .is_some_and(|button| button.disabled() == Some(true))
                && window
                    .try_find(refuse.clone())
                    .is_some_and(|button| button.disabled() != Some(true))
        })? {
            return Err(format!(
                "refusal unavailable during Allow settling (Needs you: {attention})"
            )
            .into());
        }
        if attention {
            fixture.click(refuse)?;
        } else {
            fixture.window(|window, cx| window.press("cmd-3", cx))?;
        }
        fixture.wait("request-scoped refusal", |view| {
            view.snapshot_permission_sent(&first.id)
        })?;
        if fixture.read(|view| view.snapshot_permission_sent(&second.id)) {
            return Err("refusal answered a different waiting request".into());
        }
    }
    log::info!(
        "Allow-only permissions refused during settling from the Deck shortcut and Needs you, one request at a time."
    );
    undescribed_never_allows()
}

fn undescribed_never_allows() -> Result<()> {
    use std::time::Duration;

    use avcode_engine::{EngineConfig, PermissionDetails, Script};
    use avcode_events::{
        PermissionDescription, PermissionOption, PermissionOptionId, PermissionOptionKind,
        PermissionTarget, ThreadEvent, ToolCall, ToolCallId, ToolKind,
    };
    use gpui_kit::component::ThemeMode;
    use gpui_kit::{px, size};

    let tool = ToolCallId::new("incomplete-write");
    let mut call = ToolCall::new(tool.clone(), "Write a note", ToolKind::Edit);
    call.raw_input = Some(r#"{"file_path":"/prepared/notes"}"#.into());
    let script = Script::new()
        .emit(Duration::ZERO, ThreadEvent::ToolCall(call))
        .ask_permission_with_details(
            Duration::ZERO,
            tool,
            vec![PermissionOption {
                id: PermissionOptionId::new("allow"),
                label: "Allow".into(),
                kind: PermissionOptionKind::AllowOnce,
            }],
            PermissionDetails {
                target: Some(PermissionTarget::Review {
                    description: PermissionDescription::Undescribed {
                        tool: "Write".into(),
                        reason: avcode_events::PermissionIssue::MissingInput,
                    },
                    scope: None,
                    target: None,
                }),
                ..Default::default()
            },
        );
    let config = EngineConfig::default()
        .script_delay_factor(0.)
        .script(super::SCRIPT, script);
    let mut fixture =
        super::Fixture::with_config(config, size(px(1080.), px(760.)), ThemeMode::Light)?;
    let thread = open(&mut fixture, 1)?;
    let request = fixture
        .read(|view| {
            view.delegation_summary(&thread)?
                .pending_permissions
                .first()
                .cloned()
        })
        .ok_or("missing the undescribed request")?;
    let attention_allow = format!("answer-{thread}-{}-allow", request.id.0);
    fixture.permission_ready()?;
    assert_blocked(&mut fixture, "permission-allow")?;
    fixture.window(|window, cx| window.press("cmd-1", cx))?;
    fixture.click("needs-you")?;
    fixture.permission_ready()?;
    assert_blocked(&mut fixture, &attention_allow)?;
    fixture.update(|view, window, cx| {
        view.snapshot_focus_attention_permission(&thread, &request.id, window, cx);
    })?;
    fixture.window(|window, cx| window.press("space", cx))?;
    if fixture.read(|view| view.snapshot_permission_sent(&request.id)) {
        return Err("an undescribed permission was allowed".into());
    }
    log::info!(
        "Undescribed permission stayed blocked on the Deck and Needs you by pointer and keyboard."
    );
    Ok(())
}

fn assert_blocked(fixture: &mut super::Fixture, button: &str) -> Result<()> {
    if !fixture.window(|window, _| {
        window
            .try_find(button.to_owned())
            .is_some_and(|control| control.disabled() == Some(true))
    })? {
        return Err(format!("{button} was enabled for an undescribed request").into());
    }
    fixture.click(button.to_owned())
}
