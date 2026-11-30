//! Regression for scroll propagation from a nested terminal pane.

use gpui_kit::test::TestEventExt as _;
use gpui_kit::{Bounds, InputEvent as _, Pixels, ScrollDelta, ScrollEvent, base, point, px};

use super::{Fixture, Result, workspace};
use crate::snapshots::scenes;

pub(in crate::snapshots::shell) fn verify() -> Result<()> {
    let mut fixture = workspace()?;
    let id = fixture.start("tool-calls", None)?;
    fixture.prompt("Review the test output")?;
    fixture.wait("the tool calls to finish", scenes::ended)?;
    let (list, item) = fixture
        .read(|view| {
            let tab = view.active_tab()?;
            let copy = tab.copy.borrow();
            let item = copy.items().iter().position(|item| {
                matches!(item, crate::thread::Item::Tool(call)
                if call.content.iter().any(|output| {
                    matches!(output, avcode_events::ToolCallContent::Terminal { .. })
                }))
            })?;
            Some((tab.list.clone(), item))
        })
        .ok_or("no terminal output in the prepared thread")?;
    fixture.update(|view, _, cx| view.reveal_conversation_item(&id, item, true, cx))?;
    fixture.frame()?;
    fixture.click(("full-output", 0_usize))?;
    fixture.frame()?;
    let anchor = list.logical_scroll_top();
    let before = terminal_text(&mut fixture)?;
    let position = point(
        before.left() + px(12.),
        before.top().max(list.viewport_bounds().top()) + px(12.),
    );
    fixture.window(|window, cx| {
        window.pointer_move(position, None, cx);
        window.dispatch_event(
            ScrollEvent {
                position,
                delta: ScrollDelta::Pixels(point(px(0.), px(-48.))),
                ..Default::default()
            }
            .to_platform_input(),
            cx,
        );
    })?;
    fixture.frame()?;
    let after = terminal_text(&mut fixture)?;
    if list.logical_scroll_top() != anchor {
        return Err("scrolling the terminal output moved the conversation instead".into());
    }
    if after.top() >= before.top() {
        return Err(format!(
            "wheel at {position:?} did not move the terminal output from {:?} to {:?}",
            before.top(),
            after.top()
        )
        .into());
    }
    Ok(())
}

fn terminal_text(fixture: &mut Fixture) -> Result<Bounds<Pixels>> {
    fixture.window(|window, _| {
        base::test_support::texts(window)
            .iter()
            .find(|text| text.text().contains("Finished test profile"))
            .map(base::test_support::TextSnapshot::bounds)
            .ok_or("the full terminal output is missing".into())
    })?
}
