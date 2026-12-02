//! Every clipboard write avcode makes goes through here and is counted, so
//! a copy that takes a while (Copy thread) can tell whether anything was
//! copied meanwhile, by anyone and whatever it holds: on macOS the
//! pasteboard's own change count rises on every write, the same text
//! copied again by a text field or another app included; elsewhere avcode's
//! own writes are counted and the clipboard's item compared.

use gpui_kit::{App, ClipboardItem, Global};

#[cfg(target_os = "macos")]
mod macos;

/// How many times avcode has written the clipboard.
#[derive(Default)]
struct Writes(u64);

impl Global for Writes {}

/// Writes the clipboard and counts the write.
pub(crate) fn write(cx: &mut App, item: ClipboardItem) {
    cx.default_global::<Writes>().0 += 1;
    cx.write_to_clipboard(item);
}

/// What changes whenever the clipboard is written, read without reading
/// what it holds: avcode's writes and the system's change count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Stamp {
    writes: u64,
    system: Option<isize>,
}

#[cfg(test)]
impl Stamp {
    pub(crate) fn for_tests(writes: u64, system: Option<isize>) -> Self {
        Self { writes, system }
    }
}

pub(crate) fn stamp(cx: &App) -> Stamp {
    Stamp {
        writes: cx.try_global::<Writes>().map_or(0, |writes| writes.0),
        system: system_change_count(),
    }
}

fn system_change_count() -> Option<isize> {
    #[cfg(target_os = "macos")]
    let count = macos::change_count();
    #[cfg(not(target_os = "macos"))]
    let count = None;
    count
}

/// The clipboard as it was at one moment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Mark {
    stamp: Stamp,
    item: Option<ClipboardItem>,
}

pub(crate) fn mark(cx: &App) -> Mark {
    Mark {
        stamp: stamp(cx),
        item: cx.read_from_clipboard(),
    }
}

/// Whether nothing was copied between the two marks: the system counted no
/// write, avcode wrote nothing and the clipboard holds the same item.
pub(crate) fn unchanged(then: &Mark, now: &Mark) -> bool {
    then == now
}

#[cfg(test)]
mod tests {
    use gpui_kit::{ClipboardEntry, Image, ImageFormat};

    use super::*;

    #[test]
    fn any_copy_in_between_counts_as_a_change() {
        let text = |text: &str| Some(ClipboardItem::new_string(text.into()));
        let image = Some(ClipboardItem {
            entries: vec![ClipboardEntry::Image(Image::from_bytes(
                ImageFormat::Png,
                vec![1, 2, 3],
            ))],
        });
        let mark = |writes, system, item: Option<ClipboardItem>| Mark {
            stamp: Stamp { writes, system },
            item,
        };
        for (then, now, expected) in [
            (
                mark(3, Some(7), text("a")),
                mark(3, Some(7), text("a")),
                true,
            ),
            (mark(3, None, None), mark(3, None, None), true),
            // avcode copied the same text again (Copy message, for one).
            (
                mark(3, Some(7), text("a")),
                mark(4, Some(8), text("a")),
                false,
            ),
            // The same text copied again by a text field or another app:
            // only the system's count says so.
            (
                mark(3, Some(7), text("a")),
                mark(3, Some(8), text("a")),
                false,
            ),
            // An image copied elsewhere, over an empty clipboard or text.
            (mark(3, None, None), mark(3, None, image.clone()), false),
            (mark(3, None, text("a")), mark(3, None, image), false),
            (mark(3, None, text("a")), mark(3, None, text("b")), false),
        ] {
            assert_eq!(unchanged(&then, &now), expected, "{then:?} {now:?}");
        }
    }
}
