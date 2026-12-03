//! Copy output on a command whose earlier output was cut: the clipboard
//! says how much was left out before the tail, as the card does.

use avcode_events::{ThreadEvent, ToolCall, ToolCallContent, ToolCallId, ToolKind, ToolStatus};
use gpui_kit::component::ThemeMode;
use gpui_kit::{px, size};

use super::{opening, stop};
use crate::snapshots::thread_setup::timeline;
use crate::snapshots::{Fixture, Result};

pub(super) fn copy_output_names_the_omission() -> Result<()> {
    let mut fixture = Fixture::new(
        "markdown-tour",
        0.,
        size(px(1080.), px(760.)),
        ThemeMode::Light,
    )?;
    let mut call = ToolCall::new(ToolCallId::new("build"), "Run the build", ToolKind::Execute);
    call.status = ToolStatus::Completed;
    call.content = vec![
        ToolCallContent::TerminalOmitted {
            omitted_bytes: 16_384,
        },
        ToolCallContent::Terminal {
            output: "the last line of the build\n".into(),
            exit_code: Some(0),
        },
    ];
    timeline::apply(
        &mut fixture,
        vec![opening(), ThreadEvent::ToolCall(call), stop(None)],
    )?;
    fixture.frame()?;
    let id = fixture
        .read(|view| view.active_tab().map(|tab| tab.info.id.clone()))
        .ok_or("no command thread")?;
    fixture.update(|view, _, cx| view.reveal_conversation_item(&id, 1, true, cx))?;
    fixture.frame()?;
    fixture.click(("copy-output", 1usize))?;
    let copied = fixture.window(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))?;
    let expected = format!(
        "{}\n\nthe last line of the build\n",
        crate::thread_markdown::terminal_omission(16_384)
    );
    if copied.as_deref() != Some(expected.as_str()) {
        return Err(format!("Copy output left out the omission: {copied:?}").into());
    }
    Ok(())
}
