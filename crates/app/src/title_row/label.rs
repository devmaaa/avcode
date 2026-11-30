//! Single-line breadcrumb labels with a visual-end ellipsis.

use gpui_kit::*;
use unicode_segmentation::UnicodeSegmentation as _;

use crate::theme::scale::typography;

const ELLIPSIS: &str = "…";

pub(super) fn label(text: SharedString, font: Font, color: Hsla) -> impl IntoElement {
    canvas(
        move |bounds, window, _| {
            let shape = |text: &str| {
                window.text_system().shape_line(
                    text.to_owned().into(),
                    typography::LABEL.size,
                    &[TextRun {
                        len: text.len(),
                        font: font.clone(),
                        color,
                        ..Default::default()
                    }],
                    None,
                )
            };
            let text = text.replace(['\n', '\r'], " ");
            let full = shape(&text);
            if full.width() <= bounds.size.width {
                return (full, None);
            }
            let ellipsis = shape(ELLIPSIS);
            let prefix = fit(&text, |prefix| {
                shape(prefix).width() + ellipsis.width() <= bounds.size.width
            });
            let rtl =
                visual_start_is_right(&shape(&format!("{ELLIPSIS}{text}{ELLIPSIS}")), text.len());
            let prefix = shape(prefix);
            if rtl {
                (ellipsis, Some(prefix))
            } else {
                (prefix, Some(ellipsis))
            }
        },
        |bounds, (first, second), window, cx| {
            let origin = bounds.origin;
            let height = typography::LABEL.line_height;
            let _ = first.paint(origin, height, TextAlign::Left, None, window, cx);
            if let Some(second) = second {
                let next = origin + point(first.width(), px(0.));
                let _ = second.paint(next, height, TextAlign::Left, None, window, cx);
            }
        },
    )
    .w_full()
    .h(typography::LABEL.line_height)
}

/// The shaper has already resolved paragraph direction. Neutral glyphs at
/// either edge expose that direction even when the title ends in a Latin run.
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
