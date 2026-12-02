//! Opening a large saved tool result lays out one bounded part, as a long
//! message does, never the whole text at once.

use std::time::Duration;

use avcode_engine::{EngineConfig, Script};
use avcode_events::{ThreadEvent, ToolCall, ToolCallContent, ToolCallId, ToolKind, ToolStatus};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size};

use crate::snapshots::{Fixture, Result, scenes};
use crate::thread::Item;

const SCRIPT: &str = "saved-read-result";

pub(super) fn opens_in_parts() -> Result<()> {
    let mut call = ToolCall::new(
        ToolCallId::new("read"),
        "Read the build log",
        ToolKind::Read,
    );
    call.status = ToolStatus::Completed;
    let text: String = (0..20_000)
        .map(|line| format!("Line {line} of the saved build log.\n"))
        .collect();
    call.content = vec![ToolCallContent::Text { text }];
    let config = EngineConfig::default().script_delay_factor(0.).script(
        SCRIPT,
        Script::new().emit(Duration::ZERO, ThreadEvent::ToolCall(call)),
    );
    let mut fixture = Fixture::with_config(config, size(px(960.), px(700.)), ThemeMode::Light)?;
    let id = fixture.start(SCRIPT, None)?;
    fixture.prompt("Read the log.")?;
    fixture.wait("the turn with the saved result", scenes::ended)?;
    let tool = fixture
        .read(|view| {
            let tab = view.active_tab()?;
            let copy = tab.copy.borrow();
            copy.items().iter().position(
                |item| matches!(item, Item::Tool(call) if call.payload.content_at.is_some()),
            )
        })
        .ok_or("the log did not keep the large result aside as saved content")?;
    fixture.update(|view, _, cx| view.reveal_conversation_item(&id, tool, true, cx))?;
    fixture.frame()?;
    fixture.click(("load-tool-content", tool))?;
    fixture.wait("the saved result to load", |view| {
        view.active_tab().is_some_and(|tab| {
            let copy = tab.copy.borrow();
            matches!(&copy.items()[tool], Item::Tool(call)
                if call.payload.content_at.is_some_and(|seq| tab.tool_review.borrow().content(seq).is_some()))
        })
    })?;
    fixture.frame()?;
    let parted = fixture.window(|window, _| {
        window
            .try_find("first-part")
            .is_some_and(|button| button.visible())
    })?;
    if !parted {
        return Err("a large saved result was laid out whole instead of by parts".into());
    }
    Ok(())
}
