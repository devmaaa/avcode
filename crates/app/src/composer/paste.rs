//! What a paste into a draft inserts and says, decided from the clipboard's
//! entries. Images and files cannot be sent yet; text always pastes, and the
//! clipboard itself is never changed.

use gpui_kit::ClipboardEntry;

pub(crate) const IMAGE_ONLY: &str =
    "Images can't be sent yet, so nothing was pasted. The image is still on the clipboard.";
pub(crate) const IMAGE_LEFT_OUT: &str =
    "Images can't be sent yet. The text was pasted and the image was left out.";
pub(crate) const FILES_AS_PATHS: &str =
    "Files can't be attached yet, so their paths were pasted as text.";

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Plan {
    /// Text avcode inserts itself in place of the editor's own paste.
    pub(crate) replace: Option<String>,
    /// Bytes the paste adds to the draft, for the draft limit.
    pub(crate) inserted: usize,
    pub(crate) notice: Option<&'static str>,
}

pub(crate) fn plan(entries: &[ClipboardEntry]) -> Plan {
    let mut text = 0;
    let mut images = false;
    let mut paths = Vec::new();
    for entry in entries {
        match entry {
            ClipboardEntry::String(string) => text += string.text().len(),
            ClipboardEntry::Image(_) => images = true,
            ClipboardEntry::ExternalPaths(external) => paths.extend(external.paths()),
        }
    }
    if !paths.is_empty() {
        // The editor would paste the pasteboard's text, often bare file
        // names, or several paths run together. One full path per line is
        // what a harness can use.
        let joined = paths
            .iter()
            .map(|path| path.to_string_lossy())
            .collect::<Vec<_>>()
            .join("\n");
        return Plan {
            inserted: joined.len(),
            replace: Some(joined),
            notice: Some(FILES_AS_PATHS),
        };
    }
    Plan {
        replace: None,
        inserted: text,
        notice: images.then_some(if text == 0 {
            IMAGE_ONLY
        } else {
            IMAGE_LEFT_OUT
        }),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use gpui_kit::{ClipboardString, ExternalPaths, Image, ImageFormat};

    use super::*;

    fn image() -> ClipboardEntry {
        ClipboardEntry::Image(Image::from_bytes(ImageFormat::Png, vec![1, 2, 3]))
    }

    fn text(text: &str) -> ClipboardEntry {
        ClipboardEntry::String(ClipboardString::new(text.into()))
    }

    fn files(paths: &[&str]) -> ClipboardEntry {
        ClipboardEntry::ExternalPaths(ExternalPaths(paths.iter().map(PathBuf::from).collect()))
    }

    #[test]
    fn a_paste_says_what_it_left_out_and_keeps_every_bit_of_text() {
        let plan_of = |replace: Option<&str>, inserted, notice| Plan {
            replace: replace.map(str::to_owned),
            inserted,
            notice,
        };
        for (entries, expected) in [
            (vec![text("plain")], plan_of(None, 5, None)),
            (vec![image()], plan_of(None, 0, Some(IMAGE_ONLY))),
            (
                vec![text("caption"), image()],
                plan_of(None, 7, Some(IMAGE_LEFT_OUT)),
            ),
            (
                vec![files(&["/work/a.rs", "/work/b c.rs"]), text("a.rs\nb c.rs")],
                plan_of(Some("/work/a.rs\n/work/b c.rs"), 23, Some(FILES_AS_PATHS)),
            ),
            (vec![], plan_of(None, 0, None)),
        ] {
            assert_eq!(plan(&entries), expected);
        }
    }
}
