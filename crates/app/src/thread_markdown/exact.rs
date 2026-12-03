//! Exact values in the copied text: a question's option labels and the
//! answers chosen or typed, a permission's typed target and offered
//! choices. Each value is its own code span, or a fenced block when it runs
//! over lines, so none of its characters (backticks, `·`, `#`, emphasis,
//! links) can change how it reads, and no two values are ever joined into
//! one. Each value is spelled exactly as the permission review and the
//! reviewed-value lines draw it (`permission::value::ValueLine`): invisible
//! and control characters and line breaks become markers (`⟨U+200B⟩`,
//! `⟨LF⟩`), and the marker characters themselves are escaped when they occur
//! in a value, so two different values never copy as the same text.

use std::fmt::Write as _;

use super::{backticks, fence};
use crate::permission::{value::ValueLine, visible_controls};

/// Writes `value` as one list item, `- {lead}` then the value, with `note`
/// (prose, such as an option's description) after it.
pub(super) fn item(markdown: &mut String, lead: &str, value: &str, note: Option<&str>) {
    let _ = write!(markdown, "- {lead}");
    value_at(markdown, value, "  ", note);
}

/// Writes `value` as one paragraph after `lead`.
pub(super) fn line(markdown: &mut String, lead: &str, value: &str) {
    markdown.push_str(lead);
    value_at(markdown, value, "", None);
    markdown.push('\n');
}

/// A value on one line as a code span, `note` after it on the same line;
/// one over lines as a fenced block below, indented to stay inside a list
/// item, and `note` after the block.
fn value_at(markdown: &mut String, value: &str, indent: &str, note: Option<&str>) {
    let shown = ValueLine::of(value).text().to_owned();
    let note = note.map(visible_controls);
    if let Some(span) = span(&shown) {
        match note {
            Some(note) => {
                let _ = writeln!(markdown, "{span}: {note}");
            }
            None => {
                let _ = writeln!(markdown, "{span}");
            }
        }
        return;
    }
    markdown.push_str("\n\n");
    let mut block = String::new();
    fence(&mut block, "text", &shown);
    for line in block.trim_end_matches('\n').split('\n') {
        if line.is_empty() {
            markdown.push('\n');
        } else {
            let _ = writeln!(markdown, "{indent}{line}");
        }
    }
    if let Some(note) = note {
        let _ = writeln!(markdown, "\n{indent}{note}");
    }
}

/// A code span holding exactly `value`, or `None` when no span can: a
/// value over lines, an empty one or one of spaces only (a span would trim
/// or fold them).
fn span(value: &str) -> Option<String> {
    if value.contains(['\n', '\r']) || value.trim_matches(' ').is_empty() {
        return None;
    }
    let delimiter = backticks(value);
    // CommonMark drops one space at each end when both are there, so a
    // padded value keeps a leading or trailing backtick or space.
    let pad = if value.starts_with(['`', ' ']) || value.ends_with(['`', ' ']) {
        " "
    } else {
        ""
    };
    Some(format!("{delimiter}{pad}{value}{pad}{delimiter}"))
}

/// Every code span and code block of `copied` as a Markdown parser reads
/// them, for the checks that each exact value comes back whole.
#[cfg(any(test, feature = "snapshots"))]
pub(crate) fn code_values(copied: &str) -> Vec<String> {
    fn walk(node: &markdown::mdast::Node, out: &mut Vec<String>) {
        match node {
            markdown::mdast::Node::InlineCode(code) => out.push(code.value.clone()),
            markdown::mdast::Node::Code(code) => out.push(code.value.clone()),
            _ => {}
        }
        for child in node.children().into_iter().flatten() {
            walk(child, out);
        }
    }
    let mut out = Vec::new();
    if let Ok(root) = markdown::to_mdast(copied, &markdown::ParseOptions::gfm()) {
        walk(&root, &mut out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::span;

    #[test]
    fn a_span_holds_backticks_and_edge_spaces_and_refuses_what_it_cannot() {
        assert_eq!(span("a · b").as_deref(), Some("`a · b`"));
        assert_eq!(span("x ``y`` z").as_deref(), Some("```x ``y`` z```"));
        assert_eq!(span("`edge").as_deref(), Some("`` `edge ``"));
        assert_eq!(span(" lead").as_deref(), Some("`  lead `"));
        assert_eq!(span("two\nlines"), None);
        assert_eq!(span("   "), None);
        assert_eq!(span(""), None);
    }
}
