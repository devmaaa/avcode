//! Cases 8.09 and 8.10, exercised by switching actual scripted threads.

use std::ops::Range;

use avcode_events::ThreadId;
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{ClipboardItem, px, size};

use crate::snapshots::{Fixture, Result};

pub(super) fn undo() -> Result<()> {
    let mut fixture = fixture()?;
    let first = thread(&mut fixture)?;
    paste(&mut fixture, "First group")?;
    paste(&mut fixture, " and second group")?;
    let second = fixture.start("native-subagents", None)?;
    paste(&mut fixture, "Draft B")?;
    fixture.open(&first)?;
    fixture.window(|window, cx| window.press("cmd-z", cx))?;
    draft_is(&mut fixture, "First group")?;
    fixture.open(&second)?;
    draft_is(&mut fixture, "Draft B")?;
    fixture.window(|window, cx| window.press("cmd-z", cx))?;
    draft_is(&mut fixture, "")?;
    fixture.open(&first)?;
    draft_is(&mut fixture, "First group")?;
    fixture.window(|window, cx| window.press("cmd-shift-z", cx))?;
    draft_is(&mut fixture, "First group and second group")
}

#[derive(Debug, PartialEq)]
struct Viewport {
    caret: usize,
    selection: Range<usize>,
    reversed: bool,
    scroll: f64,
    rows: Option<Range<usize>>,
}

pub(super) fn viewport() -> Result<()> {
    let mut fixture = fixture()?;
    let first = thread(&mut fixture)?;
    paste(&mut fixture, &"First draft 🧪\n".repeat(50))?;
    let a = place(&mut fixture, false, -530.)?;
    let second = fixture.start("native-subagents", None)?;
    paste(&mut fixture, &"Second draft 日本語\n".repeat(70))?;
    let b = place(&mut fixture, true, -840.)?;
    fixture.open(&first)?;
    if a != current(&mut fixture)? {
        return Err("Switching back lost the caret or viewport of the first draft".into());
    }
    fixture.open(&second)?;
    if b != current(&mut fixture)? {
        return Err(
            "Switching back lost the selection, its direction, or the second viewport".into(),
        );
    }
    for _ in 0..25 {
        fixture.start("native-subagents", None)?;
        if fixture.read(|view| view.snapshot_tab_count()) > 16 {
            return Err("Opening a thread exceeded the loaded-thread bound".into());
        }
    }
    fixture.open(&first)?;
    draft_is(&mut fixture, &"First draft 🧪\n".repeat(50))?;
    if a != current(&mut fixture)? {
        return Err("Dropping old undo history also lost the draft's caret or viewport".into());
    }
    Ok(())
}

fn place(fixture: &mut Fixture, select: bool, scroll: f64) -> Result<Viewport> {
    let input = fixture.read(|view| view.snapshot_composer());
    fixture.window(|_, cx| {
        input.update(cx, |editor, cx| {
            let end = editor.value().len() - 1;
            let start = if select { end - 20 } else { end };
            editor.set_selected_range_with_direction(start..end, select, cx);
            editor.set_scroll_y_f64(scroll, cx);
        });
    })?;
    fixture.frame()?;
    let viewport = current(fixture)?;
    if viewport.scroll >= 0. || viewport.selection.is_empty() == select {
        return Err(format!(
            "The draft viewport did not reach the expected edit state: {viewport:?}"
        )
        .into());
    }
    Ok(viewport)
}

fn current(fixture: &mut Fixture) -> Result<Viewport> {
    let input = fixture.read(|view| view.snapshot_composer());
    fixture.window(|_, cx| {
        let editor = input.read(cx);
        Viewport {
            caret: editor.cursor(),
            selection: editor.selected_range(),
            reversed: editor.is_selection_reversed(),
            scroll: editor.scroll_y_f64(),
            rows: editor.visible_row_range(),
        }
    })
}

fn fixture() -> Result<Fixture> {
    Fixture::new(
        "native-subagents",
        0.,
        size(px(670.), px(440.)),
        ThemeMode::Light,
    )
}

fn thread(fixture: &mut Fixture) -> Result<ThreadId> {
    fixture
        .read(|view| view.active_tab().map(|tab| tab.info.id.clone()))
        .ok_or_else(|| "no fixture thread".into())
}

fn paste(fixture: &mut Fixture, text: &str) -> Result<()> {
    fixture.window(|window, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
        window.press("cmd-v", cx);
    })?;
    fixture.frame()?;
    Ok(())
}

fn draft_is(fixture: &mut Fixture, expected: &str) -> Result<()> {
    fixture.wait("the expected draft text", |view| {
        view.active_tab()
            .is_some_and(|tab| tab.draft.as_ref() == expected)
    })
}
