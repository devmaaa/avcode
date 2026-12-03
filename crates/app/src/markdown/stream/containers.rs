//! Bound the Markdown passed back to the parser for a growing container.
//! Each boundary comes from the parsed tree. A continuation carries just
//! enough source to restore the open containers at the start of the window.

use std::borrow::Cow;

use markdown::mdast::Node;

use super::super::{source, syntax};
use super::Kind;

#[derive(Debug, Default)]
pub(super) struct Continuation {
    pub(super) prefix: String,
    number: Option<Number>,
    table: bool,
    joined: bool,
}

#[derive(Debug)]
struct Number {
    /// Byte offset of the first digit in the retained raw source.
    at: usize,
    ordinal: u32,
}

pub(super) struct Cut {
    pub(super) at: usize,
    pub(super) next: Continuation,
}

impl Continuation {
    pub(super) fn kind(&self, fallback: Kind) -> Kind {
        if self.table {
            Kind::TableRows
        } else if self.joined {
            Kind::Continuation
        } else {
            fallback
        }
    }

    pub(super) fn display<'a>(&self, source: &'a str) -> Cow<'a, str> {
        let Some(number) = &self.number else {
            return Cow::Borrowed(source);
        };
        let at = self.prefix.len() + number.at;
        let Some(rest) = source.get(at..) else {
            return Cow::Borrowed(source);
        };
        let width = rest.bytes().take_while(u8::is_ascii_digit).count();
        if width == 0 {
            return Cow::Borrowed(source);
        }
        Cow::Owned(format!(
            "{}{}{}",
            &source[..at],
            number.ordinal,
            &rest[width..]
        ))
    }
}

/// Try siblings first, then the open child. The path keeps list-item markers
/// that a continuation line needs for its indentation to retain meaning.
pub(super) fn cut(source: &str, mut node: &Node, context: &Continuation) -> Option<Cut> {
    let mut items = Vec::new();
    loop {
        if let Some(cut) = siblings(source, node, context, &items) {
            return Some(cut);
        }
        match node {
            Node::Code(_) => return nested_fence(source, node, &items),
            Node::List(_) | Node::Blockquote(_) => {}
            Node::ListItem(_) => {
                let marker = syntax::span(node)?.start;
                let width = marker_width(source.get(marker..)?)?;
                items.push((line_start(source, marker), marker + width));
            }
            _ => return None,
        }
        node = node.children()?.last()?;
    }
}

fn siblings(
    source: &str,
    node: &Node,
    context: &Continuation,
    items: &[(usize, usize)],
) -> Option<Cut> {
    let children = node.children()?;
    let last = syntax::span(children.last()?)?.start;
    let at = line_start(source, last);
    if at <= context.prefix.len() || children.len() < 2 {
        return None;
    }
    let mut next = Continuation {
        joined: true,
        ..Continuation::default()
    };
    match node {
        Node::List(list) => {
            next.prefix = envelope(source, items, at);
            let first = syntax::span(children.first()?)?.start;
            if let Some(start) = list.start {
                let ordinal = context
                    .number
                    .as_ref()
                    .filter(|number| context.prefix.len() + number.at == first)
                    .map_or(start, |number| number.ordinal);
                next.number = Some(Number {
                    at: last - at,
                    ordinal: ordinal.saturating_add(u32::try_from(children.len() - 1).ok()?),
                });
            }
        }
        Node::Blockquote(_) => next.prefix = envelope(source, items, at),
        Node::Table(_) => {
            let header = line_start(source, syntax::span(children.first()?)?.start);
            let body = line_start(source, syntax::span(children.get(1)?)?.start);
            next.prefix = envelope(source, items, header);
            next.prefix.push_str(source.get(header..body)?);
            next.table = true;
        }
        _ => return None,
    }
    Some(Cut { at, next })
}

fn nested_fence(source_text: &str, node: &Node, items: &[(usize, usize)]) -> Option<Cut> {
    let span = syntax::span(node)?;
    let start = line_start(source_text, span.start);
    let opener = &source_text[span.start..span.end];
    let (line, _) = opener.split_once('\n')?;
    let fence = source::fence_after(line, None)?;
    // Keep native chart descriptions together. Their live placeholder is
    // still updated by the cadence for a block without a child boundary.
    if fence.chart {
        return None;
    }
    let body = span.start + line.len() + 1;
    let at = line_start(source_text, span.end);
    if at <= body {
        return None;
    }
    let last = source_text
        .get(at..span.end)?
        .trim_start_matches([' ', '\t', '>']);
    source::fence_after(last, Some(fence))?;
    let mut prefix = envelope(source_text, items, start);
    prefix.push_str(source_text.get(start..body)?);
    Some(Cut {
        at,
        next: Continuation {
            prefix,
            joined: true,
            ..Continuation::default()
        },
    })
}

fn envelope(source: &str, items: &[(usize, usize)], before: usize) -> String {
    let mut prefix = String::new();
    for (index, &(line, end)) in items.iter().enumerate() {
        if line >= before || items.get(index + 1).is_some_and(|next| next.0 == line) {
            continue;
        }
        if let Some(markers) = source.get(line..end) {
            prefix.push_str(markers);
            prefix.push('\n');
        }
    }
    prefix
}

fn marker_width(line: &str) -> Option<usize> {
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    let prefix = if digits == 0 { 1 } else { digits + 1 };
    let after = line.get(prefix..)?;
    let padding = after
        .bytes()
        .take_while(|byte| matches!(byte, b' ' | b'\t'))
        .count();
    Some(prefix + padding.clamp(1, 4).min(after.len()))
}

fn line_start(source: &str, at: usize) -> usize {
    source
        .get(..at)
        .and_then(|head| head.rfind('\n'))
        .map_or(0, |at| at + 1)
}
