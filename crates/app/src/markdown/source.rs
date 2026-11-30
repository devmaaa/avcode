//! A bounded display source. The thread copy retains the original Markdown.

use std::borrow::Cow;

const DISPLAY_BYTES: usize = 24 * 1024;
const DISPLAY_LINES: usize = 160;
const TOKEN_BYTES: usize = 1536;

#[derive(Clone, Copy)]
pub(super) struct Preview<'a> {
    pub(super) text: &'a str,
    pub(super) shortened: bool,
}

pub(super) fn preview(text: &str) -> Preview<'_> {
    let end = text.floor_char_boundary(DISPLAY_BYTES.min(text.len()));
    let mut lines = 0;
    let mut fence: Option<Fence> = None;
    for (offset, line) in line_offsets(&text[..end]) {
        let chart_body = fence.is_some_and(|fence| fence.chart);
        fence = fence_after(line, fence);
        if chart_body {
            // Chart descriptions have their own bound and can be compact JSON.
            continue;
        }
        let limit = if lines == DISPLAY_LINES {
            Some(0)
        } else {
            token_limit(line)
        };
        if let Some(limit) = limit {
            return Preview {
                text: &text[..offset + limit],
                shortened: true,
            };
        }
        lines += 1;
    }
    Preview {
        text: &text[..end],
        shortened: end < text.len(),
    }
}

fn token_limit(line: &str) -> Option<usize> {
    let mut token = 0;
    for (offset, character) in line.char_indices() {
        token = if character.is_whitespace() {
            0
        } else {
            token + character.len_utf8()
        };
        if token > TOKEN_BYTES {
            return Some(offset);
        }
    }
    None
}

/// Reference definitions and raw HTML can change the meaning of earlier blocks.
pub(super) fn needs_document(text: &str) -> bool {
    text.contains("]:") || text.contains('<')
}

/// Keep Markdown in drafts, but treat standalone indented prose as prose.
/// Explicit fenced code keeps its indentation and original source.
pub(super) fn user(text: &str) -> Cow<'_, str> {
    let mut fenced = None;
    let mut list = false;
    let mut display = String::new();
    let mut unchanged = 0;
    for (offset, line) in line_offsets(text) {
        let trimmed = line.trim_start_matches([' ', '\t']);
        let indentation = &line[..line.len() - trimmed.len()];
        let indented = is_code_indent(indentation);
        if fenced.is_none() && !indented && !trimmed.trim().is_empty() {
            list = list_marker(trimmed) || (list && !indentation.is_empty());
        }
        if fenced.is_none() && !list && indented && !trimmed.trim().is_empty() {
            display.push_str(&text[unchanged..offset]);
            display.push_str("&#160;");
            if indentation.starts_with('\t') {
                display.push_str("   ");
            }
            unchanged = offset + 1;
        } else {
            fenced = fence_after(line, fenced);
        }
    }
    if display.is_empty() {
        Cow::Borrowed(text)
    } else {
        display.push_str(&text[unchanged..]);
        Cow::Owned(display)
    }
}

fn list_marker(line: &str) -> bool {
    let words = line.split_once([' ', '\t']).map(|(prefix, _)| prefix);
    words.is_some_and(|prefix| {
        matches!(prefix, "-" | "+" | "*")
            || prefix.strip_suffix(['.', ')']).is_some_and(|number| {
                !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())
            })
    })
}

fn line_offsets(text: &str) -> impl Iterator<Item = (usize, &str)> {
    text.split_inclusive('\n').scan(0, |offset, line| {
        let start = *offset;
        *offset += line.len();
        Some((start, line))
    })
}

fn is_code_indent(indentation: &str) -> bool {
    indentation.len() >= 4 || indentation.contains('\t')
}

#[derive(Clone, Copy)]
struct Fence {
    mark: char,
    length: usize,
    chart: bool,
}

fn fence_after(line: &str, open: Option<Fence>) -> Option<Fence> {
    let trimmed = line.trim_start_matches(' ');
    if line.len() - trimmed.len() > 3 {
        return open;
    }
    let line = trimmed;
    let Some(mark @ ('`' | '~')) = line.chars().next() else {
        return open;
    };
    let count = line.chars().take_while(|&c| c == mark).count();
    let rest = &line[count..];
    match open {
        Some(fence) if mark == fence.mark && count >= fence.length && rest.trim().is_empty() => {
            None
        }
        None if count >= 3 && (mark != '`' || !rest.contains('`')) => Some(Fence {
            mark,
            length: count,
            chart: rest
                .split_whitespace()
                .next()
                .is_some_and(|lang| lang.eq_ignore_ascii_case("chart")),
        }),
        _ => open,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_megabyte_fence_and_a_long_unicode_token_have_small_stable_previews() {
        let text = format!("```text\n{}```\n", "some output\n".repeat(100_000));
        let short = preview(&text);
        assert!(short.shortened);
        assert!(short.text.len() <= DISPLAY_BYTES);
        assert!(short.text.lines().count() <= DISPLAY_LINES);
        let token = "界".repeat(100_000);
        let short = preview(&token);
        assert!(short.shortened);
        assert_eq!(short.text.len(), TOKEN_BYTES);
        assert_eq!(preview(&token[..TOKEN_BYTES * 2]).text, short.text);
        assert_eq!(preview("Another message").text, "Another message");
    }

    #[test]
    fn user_indentation_is_prose_and_the_fenced_source_is_unchanged() {
        let text = "\tindented prose\n    continued prose\n\n```rust\n    let x = 1;\n```\n";
        assert_eq!(
            user(text),
            "&#160;   indented prose\n&#160;   continued prose\n\n```rust\n    let x = 1;\n```\n"
        );
        assert_eq!(user("- list\n  continuation"), "- list\n  continuation");
        assert_eq!(user("- list\n    continuation"), "- list\n    continuation");
    }

    #[test]
    fn compact_chart_json_reaches_the_chart_parser_without_token_clipping() {
        let values = "0.12345,".repeat(200);
        let chart = format!("```chart\n{{\"series\":[{values}1]}}\n```\n");
        assert!(chart.len() > TOKEN_BYTES);
        assert_eq!(preview(&chart).text, chart);
        assert!(!preview(&chart).shortened);
    }
}
