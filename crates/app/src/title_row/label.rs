//! Single-line breadcrumb labels with a visual-end ellipsis.

use gpui_kit::*;
use unicode_segmentation::UnicodeSegmentation as _;

use crate::theme::scale::typography;

const ELLIPSIS: &str = "…";

/// Quiet words after the title: the working folder, "· avcode".
pub(super) struct Meta {
    pub(super) text: SharedString,
    pub(super) font: Font,
    pub(super) color: Hsla,
}

/// The space between the title and its meta (8px).
const META_GAP: Pixels = px(8.);

/// The title on one line, shortened with an ellipsis at its visual end, and
/// the meta right after it at a smaller size; the meta keeps its width and
/// the title gives way.
pub(super) fn label_with_meta(
    text: SharedString,
    font: Font,
    color: Hsla,
    meta: Option<Meta>,
) -> impl IntoElement {
    canvas(
        move |bounds, window, _| {
            let shape = |text: &str, size: Pixels, font: &Font, color: Hsla| {
                window.text_system().shape_line(
                    text.to_owned().into(),
                    size,
                    &[TextRun {
                        len: text.len(),
                        font: font.clone(),
                        color,
                        ..Default::default()
                    }],
                    None,
                )
            };
            let meta = meta
                .as_ref()
                .map(|meta| shape(&meta.text, typography::CAPTION.size, &meta.font, meta.color));
            let room =
                bounds.size.width - meta.as_ref().map_or(px(0.), |meta| meta.width() + META_GAP);
            let title = |text: &str| shape(text, typography::LABEL.size, &font, color);
            let text = text.replace(['\n', '\r'], " ");
            let full = title(&text);
            if full.width() <= room {
                return (full, None, meta);
            }
            let ellipsis = title(ELLIPSIS);
            let prefix = fit(&text, |prefix| {
                title(prefix).width() + ellipsis.width() <= room
            });
            let rtl =
                visual_start_is_right(&title(&format!("{ELLIPSIS}{text}{ELLIPSIS}")), text.len());
            let prefix = title(prefix);
            if rtl {
                (ellipsis, Some(prefix), meta)
            } else {
                (prefix, Some(ellipsis), meta)
            }
        },
        |bounds, (first, second, meta), window, cx| {
            let origin = bounds.origin;
            let height = typography::LABEL_LINE;
            let _ = first.paint(origin, height, TextAlign::Left, None, window, cx);
            let mut end = origin.x + first.width();
            if let Some(second) = second {
                let next = point(end, origin.y);
                let _ = second.paint(next, height, TextAlign::Left, None, window, cx);
                end += second.width();
            }
            if let Some(meta) = meta {
                let next = point(end + META_GAP, origin.y);
                let _ = meta.paint(next, height, TextAlign::Left, None, window, cx);
            }
        },
    )
    .w_full()
    .h(typography::LABEL_LINE)
}

fn visual_start_is_right(line: &ShapedLine, text_len: usize) -> bool {
    let last = ELLIPSIS.len() + text_len;
    let position = |index| {
        line.runs
            .iter()
            .flat_map(|run| &run.glyphs)
            .find(|glyph| glyph.index == index)
            .map(|glyph| glyph.position.x)
    };
    position(0)
        .zip(position(last))
        .is_some_and(|(start, end)| start > end)
}

fn fit(text: &str, fits: impl Fn(&str) -> bool) -> &str {
    let starts: Vec<_> = text
        .grapheme_indices(true)
        .map(|(index, _)| index)
        .collect();
    let end = starts
        .partition_point(|&end| fits(&text[..end]))
        .saturating_sub(1);
    text[..starts.get(end).copied().unwrap_or(0)].trim_end()
}

#[cfg(test)]
mod tests {
    use super::fit;

    #[test]
    fn truncation_keeps_combining_marks_and_joined_emoji_together() {
        let title = "e\u{301}👩‍💻 review";
        assert_eq!(fit(title, |s| s.len() <= "e".len()), "");
        assert_eq!(fit(title, |s| s.len() <= "e\u{301}👩".len()), "e\u{301}");
        assert_eq!(fit(title, |s| s.len() <= "e\u{301}👩‍💻".len()), "e\u{301}👩‍💻");
    }
}
