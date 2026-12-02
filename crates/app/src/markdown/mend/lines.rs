//! Lines at the growing end that wait for more text before they are drawn.

use markdown::mdast::Node;

use super::last_leaf;
use crate::markdown::syntax;

/// Characters a line can hold while it may still turn into block markup:
/// a list marker or number, a heading, quote, table or math marker, a
/// fence, a rule or a setext underline, or an empty task box.
const MARKERS: &str = "-=*_+#>|:~`$[]().0123456789 \t";

/// How much of `text` to draw: all of it, or up to the start of the line
/// that waits.
pub(super) fn held(text: &str, root: &Node) -> usize {
    let line_start = text.rfind('\n').map_or(0, |at| at + 1);
    let line = &text[line_start..];
    let fence = open_fence(text, root);
    if let Some(fence) = fence {
        if fence.opening_unfinished || closing_candidate(line, fence.mark) {
            return line_start;
        }
        return text.len();
    }
    if waits(line) {
        return line_start;
    }
    if let Some(start) = table_header(text, root) {
        return start;
    }
    let backslashes = text.bytes().rev().take_while(|&b| b == b'\\').count();
    if backslashes % 2 == 1 {
        // It may escape the character that comes next.
        return text.len() - 1;
    }
    text.len()
}

/// Whether an unfinished line is still only block markers, or opens a fence.
fn waits(line: &str) -> bool {
    let body = line.trim_start_matches([' ', '\t', '>']);
    if body.is_empty() {
        return false;
    }
    let after_marker = strip_list_markers(body);
    if after_marker.starts_with("```") || after_marker.starts_with("~~~") {
        return true;
    }
    body.chars().all(|character| MARKERS.contains(character))
}

fn strip_list_markers(mut body: &str) -> &str {
    loop {
        let rest = body
            .strip_prefix(['-', '*', '+'])
            .or_else(|| {
                let digits = body.bytes().take_while(u8::is_ascii_digit).count();
                (digits > 0).then(|| body[digits..].strip_prefix(['.', ')']))?
            })
            .and_then(|rest| rest.strip_prefix([' ', '\t']));
        match rest {
            Some(rest) => body = rest.trim_start_matches([' ', '\t', '>']),
            None => return body,
        }
    }
}

#[derive(Clone, Copy)]
struct Fence {
    mark: char,
    opening_unfinished: bool,
}

/// The fenced code block open at the end of `text`, if one is.
fn open_fence(text: &str, root: &Node) -> Option<Fence> {
    let node = last_leaf(root)?;
    let Node::Code(_) = node else {
        return None;
    };
    let range = syntax::span(node)?;
    let code = text.get(range.clone())?;
    let opening = code.trim_start_matches([' ', '\t']);
    let mark = opening.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let length = opening.chars().take_while(|&c| c == mark).count();
    if length < 3 || !text[range.end..].trim().is_empty() {
        return None;
    }
    let Some((_, last)) = code.rsplit_once('\n') else {
        return Some(Fence {
            mark,
            opening_unfinished: true,
        });
    };
    let last = last.trim_start_matches([' ', '\t', '>']).trim_end();
    let closed = last.chars().take_while(|&c| c == mark).count() >= length
        && last.chars().all(|c| c == mark);
    (!closed || !text.ends_with('\n')).then_some(Fence {
        mark,
        opening_unfinished: false,
    })
}

/// Whether an unfinished line inside a fence may still become its closing
/// fence.
fn closing_candidate(line: &str, mark: char) -> bool {
    let body = line.trim_start_matches([' ', '\t', '>']);
    !body.is_empty() && body.trim_end().chars().all(|c| c == mark)
}

/// Where the last line of a paragraph at the end starts, when that line
/// starts with `|` and the next line will say whether it heads a table.
fn table_header(text: &str, root: &Node) -> Option<usize> {
    let node = root.children()?.last()?;
    let Node::Paragraph(_) = node else {
        return None;
    };
    let range = syntax::span(node)?;
    if text[range.end..].matches('\n').count() > 1 {
        return None;
    }
    let paragraph = &text[range.clone()];
    let start = paragraph.rfind('\n').map_or(0, |at| at + 1);
    paragraph[start..]
        .trim_start_matches(' ')
        .starts_with('|')
        .then_some(range.start + start)
}
