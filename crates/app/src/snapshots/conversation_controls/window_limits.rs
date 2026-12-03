//! Checks Find and Copy on a prepared thread larger than the loaded window.

use avcode_engine::{
    EngineConfig,
    stress_data::{Data, NEEDLE, SEED, Session},
};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{ClipboardItem, px, size};

use crate::conversation::search::Unsearched;
use crate::snapshots::{Fixture, Result};
use crate::thread_tab::copy_notice::CopyNotice;

pub(super) fn run() -> Result<()> {
    let data = Data::new()?;
    data.seed(
        &[Session {
            len: 16_000,
            seed: SEED,
            tool_originals: false,
        }],
        false,
        false,
    )?;
    let mut fixture = Fixture::with_config(
        EngineConfig::default().database_path(data.path()),
        size(px(670.), px(440.)),
        ThemeMode::Light,
    )?;
    fixture.open(&Data::id(0))?;
    find_scope(&mut fixture)?;
    oversized_copy(&mut fixture)
}

fn find_scope(fixture: &mut Fixture) -> Result<()> {
    fixture.update(|view, window, cx| view.open_search(window, cx))?;
    fixture.window(|window, cx| window.input(NEEDLE, cx))?;
    fixture.frame()?;
    if !fixture.read(|view| {
        view.active_tab().is_some_and(|tab| {
            tab.history.unsearched() == Some(Unsearched::Older)
                && !tab.conversation.search.count().is_empty()
        })
    }) || !fixture.window(|window, _| window.try_find("thread-search-scope").is_some())?
    {
        return Err("Find did not show that its loaded count excludes older history".into());
    }
    fixture.update(|view, window, cx| view.close_search(window, cx))?;
    log::info!("Find showed that its loaded match count excludes older history");
    Ok(())
}

fn oversized_copy(fixture: &mut Fixture) -> Result<()> {
    const BEFORE: &str = "the clipboard before Copy thread";
    fixture.window(|window, cx| {
        crate::clipboard::write(cx, ClipboardItem::new_string(BEFORE.into()));
        window.press("cmd-shift-c", cx);
    })?;
    fixture.wait("oversized Copy to finish", |view| {
        view.active_tab().is_some_and(|tab| {
            tab.copy_status
                .is_some_and(|status| status != CopyNotice::Copying)
        })
    })?;
    let notice = fixture.read(|view| view.active_tab().and_then(|tab| tab.copy_status));
    let clipboard =
        fixture.window(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))?;
    if notice != Some(CopyNotice::TooLarge) || clipboard.as_deref() != Some(BEFORE) {
        return Err(format!("large Copy did not preserve the clipboard ({notice:?})").into());
    }
    log::info!("Oversized Copy preserved the existing clipboard");
    Ok(())
}
