//! Off-screen cases for pasting what a draft cannot hold.

use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{ClipboardEntry, ClipboardItem, ExternalPaths, Image, ImageFormat, px, size};

use crate::composer::paste;
use crate::snapshots::{Fixture, Result};

/// An image pastes nothing and says why; copied files paste as their paths.
pub(super) fn image_and_files() -> Result<()> {
    let mut fixture = Fixture::new(
        "markdown-tour",
        0.,
        size(px(670.), px(440.)),
        ThemeMode::Light,
    )?;
    fixture.window(|window, cx| window.input("Keep this ", cx))?;
    let image = ClipboardItem::new_image(&Image::from_bytes(ImageFormat::Png, vec![137, 80, 78]));
    fixture.window(|window, cx| {
        cx.write_to_clipboard(image.clone());
        window.press("cmd-v", cx);
    })?;
    fixture.frame()?;
    expect(&mut fixture, "Keep this ", paste::IMAGE_ONLY)?;
    if fixture.window(|_, cx| cx.read_from_clipboard())? != Some(image) {
        return Err("pasting an image changed the clipboard".into());
    }
    let files = ClipboardItem {
        entries: vec![ClipboardEntry::ExternalPaths(ExternalPaths(
            ["/work/notes.md", "/work/plan one.md"]
                .into_iter()
                .map(Into::into)
                .collect(),
        ))],
    };
    fixture.window(|window, cx| {
        cx.write_to_clipboard(files);
        window.press("cmd-v", cx);
    })?;
    fixture.frame()?;
    expect(
        &mut fixture,
        "Keep this /work/notes.md\n/work/plan one.md",
        paste::FILES_AS_PATHS,
    )
}

fn expect(fixture: &mut Fixture, draft: &str, notice: &str) -> Result<()> {
    let (shown, said) = fixture.read(|view| {
        (
            view.active_tab().map(|tab| tab.draft.to_string()),
            view.snapshot_composer_notice(),
        )
    });
    if shown.as_deref() != Some(draft) || said.as_deref() != Some(notice) {
        return Err(format!("paste left {shown:?} and said {said:?}").into());
    }
    Ok(())
}
