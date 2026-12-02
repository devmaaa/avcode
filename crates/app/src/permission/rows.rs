//! A review text cut into the rows it is drawn in at a width, so the card
//! shapes only the rows on screen. A line of any length wraps after the
//! last space that fits, or at the last character that fits when a word is
//! longer than a row; every character is in exactly one row, in order, so
//! scrolling through the rows shows all of the text.

use std::ops::Range;

/// The rows of `text` at `width`. `advance` gives a character's width;
/// `uniform` is the width every printable ASCII character shares in a
/// monospaced face, which lets an ASCII line be cut without measuring each
/// character. A character wider than the row still gets a row of its own.
pub(crate) fn wrap(
    text: &str,
    width: f32,
    uniform: Option<f32>,
    advance: &mut impl FnMut(char) -> f32,
) -> Vec<Range<usize>> {
    let mut rows = Vec::new();
    let mut start = 0;
    for line in text.split('\n') {
        let end = start + line.len();
        // Control characters were made visible before the review is drawn
        // (`visible_controls`), so an ASCII line is printable.
        match uniform.filter(|_| line.is_ascii()) {
            Some(each) => uniform_rows(text, start..end, width, each, &mut rows),
            None => measured_rows(text, start..end, width, advance, &mut rows),
        }
        start = end + 1;
    }
    rows
}

fn uniform_rows(
    text: &str,
    line: Range<usize>,
    width: f32,
    each: f32,
    rows: &mut Vec<Range<usize>>,
) {
    let columns = ((width / each).floor() as usize).max(1);
    if line.is_empty() {
        rows.push(line);
        return;
    }
    let bytes = text.as_bytes();
    let mut at = line.start;
    while at < line.end {
        let mut end = (at + columns).min(line.end);
        if end < line.end && bytes[end] == b' ' {
            // A space at the edge hangs past it and draws nothing.
            end += 1;
        } else if end < line.end
            && let Some(space) = bytes[at..end].iter().rposition(|&b| b == b' ')
        {
            // Break after the last space in the row.
            end = at + space + 1;
        }
        rows.push(at..end);
        at = end;
    }
}

fn measured_rows(
    text: &str,
    line: Range<usize>,
    width: f32,
    advance: &mut impl FnMut(char) -> f32,
    rows: &mut Vec<Range<usize>>,
) {
    let mut row_start = line.start;
    let mut used = 0.;
    // The end of the last space in the row, and the width up to it.
    let mut after_space: Option<(usize, f32)> = None;
    for (offset, character) in text[line.clone()].char_indices() {
        let at = line.start + offset;
        let wide = advance(character);
        if used + wide > width && at > row_start && character != ' ' {
            let (end, before) = after_space.unwrap_or((at, used));
            rows.push(row_start..end);
            row_start = end;
            used -= before;
            after_space = None;
        }
        used += wide;
        if character == ' ' {
            after_space = Some((at + 1, used));
        }
    }
    rows.push(row_start..line.end);
}

/// The rows from `first` to `last` (exclusive) that a viewport shows,
/// widened by `margin` rows on each side and clamped to `count`.
pub(crate) fn window(first: usize, last: usize, margin: usize, count: usize) -> Range<usize> {
    first.saturating_sub(margin).min(count)..last.saturating_add(margin).min(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn width_of(row: &str) -> usize {
        row.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum()
    }

    fn rows(text: &str, width: f32, uniform: Option<f32>) -> Vec<&str> {
        let mut advance = |c: char| if c.is_ascii() { 1. } else { 2. };
        wrap(text, width, uniform, &mut advance)
            .into_iter()
            .map(|row| &text[row])
            .collect()
    }

    #[test]
    fn every_character_is_in_one_row_in_order() {
        let text = format!(
            "{}\n\nnext 界界界 line\n{} and words to wrap",
            "a".repeat(25),
            "b".repeat(3)
        );
        for uniform in [None, Some(1.)] {
            let drawn = rows(&text, 10., uniform);
            assert_eq!(drawn.join(""), text.replace('\n', ""), "{uniform:?}");
            // A trailing space may hang past the edge; it draws nothing.
            assert!(drawn.iter().all(|row| width_of(row.trim_end()) <= 10));
        }
        assert_eq!(
            rows("aaaaaaaaaaaaa", 5., Some(1.)),
            ["aaaaa", "aaaaa", "aaa"]
        );
        assert_eq!(rows("界界界", 3., None), ["界", "界", "界"]);
        assert_eq!(rows("", 5., Some(1.)), [""]);
        assert_eq!(rows("a\n", 5., None), ["a", ""]);
    }

    #[test]
    fn a_row_breaks_after_its_last_space() {
        for uniform in [None, Some(1.)] {
            assert_eq!(
                rows("copy the exact input", 16., uniform),
                ["copy the exact ", "input"],
                "{uniform:?}"
            );
            assert_eq!(rows("ab cdefgh", 4., uniform), ["ab ", "cdef", "gh"]);
        }
    }

    #[test]
    fn a_megabyte_line_is_cut_without_measuring_each_character() {
        let text = "x".repeat(1024 * 1024);
        let mut measured = 0;
        let mut advance = |_| {
            measured += 1;
            1.
        };
        let cut = wrap(&text, 80., Some(1.), &mut advance);
        assert_eq!(cut.len(), (1024 * 1024usize).div_ceil(80));
        assert_eq!(measured, 0);
    }

    #[test]
    fn the_window_is_clamped_to_the_rows() {
        assert_eq!(window(10, 20, 4, 100), 6..24);
        assert_eq!(window(0, 5, 4, 3), 0..3);
        assert_eq!(window(98, 120, 4, 100), 94..100);
    }
}
