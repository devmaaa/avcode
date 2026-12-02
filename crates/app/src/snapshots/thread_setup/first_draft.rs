//! The unsent first message on the New Thread screen survives leaving it.

use avcode_engine::EngineConfig;
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{ClipboardItem, size};

use super::{Fixture, Result, keys};
use crate::theme;

const UNSENT: &str = "A long first message\nthat was never sent.";

pub(in crate::snapshots) fn first_draft() -> Result<()> {
    let mut fixture = Fixture::with_config(
        EngineConfig::default().script_delay_factor(0.0),
        size(theme::MIN_WIDTH, theme::MIN_HEIGHT),
        ThemeMode::Light,
    )?;
    keys(&mut fixture, &["cmd-n"])?;
    fixture.prompt("Review the replay checks.")?;
    fixture.wait("the first thread to finish", super::super::scenes::ended)?;
    let thread = fixture
        .read(|view| view.active_tab().map(|tab| tab.info.id.clone()))
        .ok_or("no active thread")?;
    keys(&mut fixture, &["cmd-n"])?;
    fixture.window(|window, cx| window.input(UNSENT, cx))?;
    fixture.frame()?;
    over_the_limit(&mut fixture)?;
    keys(&mut fixture, &["escape"])?;
    expect_kept(&mut fixture, "after Esc")?;
    keys(&mut fixture, &["cmd-n"])?;
    fixture.update(|view, window, cx| view.select_thread(&thread, window, cx))?;
    fixture.frame()?;
    expect_kept(&mut fixture, "after selecting another thread")?;
    fixture.prompt("")?;
    fixture.wait("the kept message to start a thread", |view| {
        view.active_tab()
            .is_some_and(|tab| tab.info.id != thread && tab.copy.borrow().items().len() > 1)
    })?;
    keys(&mut fixture, &["cmd-n"])?;
    let left = fixture.read(|view| view.snapshot_new_thread_saved().to_owned());
    let shown = fixture.update(|view, _, cx| view.snapshot_draft_value(cx))?;
    if !left.is_empty() || !shown.is_empty() {
        return Err("a started first message stayed on the New Thread screen".into());
    }
    log::info!("The unsent first message survived leaving New Thread");
    Ok(())
}

/// A paste that would take the first message past the draft limit is
/// skipped with words: what the editor shows is what is saved. (An edit
/// that reaches the editor another way meets the same limit in its change
/// handler; laying out a megabyte in the editor is too slow for this check.)
fn over_the_limit(fixture: &mut Fixture) -> Result<()> {
    let oversized = "x".repeat(crate::composer::drafts::MAX_DRAFT_BYTES);
    fixture.window(|window, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(oversized));
        window.press("cmd-v", cx);
    })?;
    fixture.frame()?;
    expect_unchanged(fixture, "a paste")
}

fn expect_unchanged(fixture: &mut Fixture, edit: &str) -> Result<()> {
    let shown = fixture.update(|view, _, cx| view.snapshot_draft_value(cx))?;
    let (saved, notice) = fixture.read(|view| {
        (
            view.snapshot_new_thread_saved().to_owned(),
            view.snapshot_new_thread_notice().map(str::to_owned),
        )
    });
    if shown.as_ref() != UNSENT
        || saved != UNSENT
        || notice.as_deref() != Some(crate::composer::drafts::LIMIT_NOTICE)
    {
        return Err(format!(
            "{edit} past the draft limit changed New Thread or said nothing: shown {} bytes, saved {} bytes, notice {notice:?}",
            shown.len(),
            saved.len()
        )
        .into());
    }
    Ok(())
}

fn expect_kept(fixture: &mut Fixture, when: &str) -> Result<()> {
    if fixture.read(|view| view.snapshot_new_thread_saved() != UNSENT) {
        return Err(format!("the unsent first message was not saved {when}").into());
    }
    keys(fixture, &["cmd-n"])?;
    let shown = fixture.update(|view, _, cx| view.snapshot_draft_value(cx))?;
    if shown.as_ref() != UNSENT {
        return Err(format!("New Thread opened empty {when}: {shown:?}").into());
    }
    Ok(())
}
