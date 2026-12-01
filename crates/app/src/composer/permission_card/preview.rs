//! Collapsed permission targets retain both ends at wrapped line boundaries.

use crate::theme::scale::column::TARGET_LINES;

const EDGE_LINES: usize = 2;

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Preview<'a> {
    pub(super) head: &'a str,
    pub(super) hidden: usize,
    pub(super) tail: &'a str,
}

/// The wrapper appends soft line starts relative to each hard line.
/// Keep slices of the original source so no whitespace is lost inside an edge.
pub(super) fn preview(
    text: &str,
    mut wrap: impl FnMut(&str, &mut Vec<usize>),
) -> Option<Preview<'_>> {
    let mut starts = Vec::new();
    let mut offset = 0;
    for line in text.split('\n') {
        starts.push(offset);
        let first = starts.len();
        wrap(line, &mut starts);
        for start in &mut starts[first..] {
            *start += offset;
        }
        offset += line.len() + 1;
    }
    if starts.len() <= TARGET_LINES {
        return None;
    }

    let (head_end, tail_start) = (starts[EDGE_LINES], starts[starts.len() - EDGE_LINES]);
    let head = text[..head_end]
        .strip_suffix('\n')
        .unwrap_or(&text[..head_end]);
    Some(Preview {
        head,
        hidden: text[head.len()..tail_start].chars().count(),
        tail: &text[tail_start..],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_keeps_whole_wrapped_lines_and_counts_hidden_characters() {
        let command =
            "cargo clippy --workspace --all-targets --locked --features snapshots -- -D warnings";
        let long = "x".repeat(66);
        let wide = "界".repeat(14);
        for (input, width, expected) in [
            (command, 28, None),
            ("one\ntwo\nthree\nfour\nfive\nsix", 12, None),
            (
                long.as_str(),
                10,
                Some(Preview {
                    head: &long[..20],
                    hidden: 30,
                    tail: &long[50..],
                }),
            ),
            (
                "a\nb\nc\nd\ne\nf\ng",
                12,
                Some(Preview {
                    head: "a\nb",
                    hidden: 7,
                    tail: "f\ng",
                }),
            ),
            (
                wide.as_str(),
                4,
                Some(Preview {
                    head: "界界界界",
                    hidden: 6,
                    tail: "界界界界",
                }),
            ),
        ] {
            let actual = preview(input, |line, starts| {
                let mut used = 0;
                for (index, ch) in line.char_indices() {
                    let next = if ch == '界' { 2 } else { 1 };
                    if used + next > width {
                        starts.push(index);
                        used = 0;
                    }
                    used += next;
                }
            });
            assert_eq!(actual, expected, "{input:?} at width {width}");
        }
    }
}
