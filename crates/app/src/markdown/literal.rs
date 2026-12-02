//! Tags and character references drawn as written. The view's parser
//! reads `&amp;` as `&` and can find Markdown punctuation inside a tag
//! even with HTML rendering disabled. Escape the punctuation in tags and
//! comments before marking angle brackets and references in ordinary text.
//! Code, math, and autolinks keep their own syntax.

use std::{borrow::Cow, ops::Range};

use markdown::mdast::{Node, ReferenceKind};

use super::{reference_links, syntax};

/// `source` as the view is given it: every `<` and character reference in
/// text marked to be drawn as written.
pub(crate) fn source(written: &str) -> Cow<'_, str> {
    prepared(written).0
}

pub(super) fn prepared(written: &str) -> (Cow<'_, str>, usize) {
    let (marked, work) = html(written);
    if !marked.contains(['&', '<']) {
        return reference_links::prepared(marked, work);
    }
    let work = work + marked.len();
    let Some(root) = syntax::parse(&marked) else {
        return (marked, work);
    };
    let escaped = text(&marked, &root);
    let escaped = match escaped {
        Cow::Borrowed(_) => marked,
        Cow::Owned(text) => Cow::Owned(text),
    };
    reference_links::prepared(escaped, work)
}

#[derive(Clone, Debug)]
struct Edit<'a> {
    range: Range<usize>,
    insert: &'a str,
}

impl Edit<'_> {
    fn escape(at: usize) -> Self {
        Self {
            range: at..at,
            insert: "\\",
        }
    }
}

#[derive(Clone, Copy)]
enum Mark {
    Text,
    Html,
    CommentBlock,
    TagWithPipe,
}

pub(super) fn text<'a>(source: &'a str, root: &Node) -> Cow<'a, str> {
    let mut edits = Vec::new();
    collect(source, root, Mark::Text, &mut edits);
    apply(source, &edits)
}

/// Recognize literal tag and comment spans without changing the dialect
/// used to draw them. Code, math and link destinations are outside them.
pub(super) fn html(source: &str) -> (Cow<'_, str>, usize) {
    if !source.contains('<') {
        return (Cow::Borrowed(source), 0);
    }
    let mut edits = Vec::new();
    if let Some(root) = syntax::inline_html(source) {
        collect(source, &root, Mark::Html, &mut edits);
    }
    let mut work = source.len();
    if source.contains("<!--") && source.contains('\n') {
        work += source.len();
        if let Some(root) = syntax::comment_blocks(source) {
            collect(source, &root, Mark::CommentBlock, &mut edits);
        }
    }
    if source.contains('|') {
        work += source.len();
        if let Some(root) = syntax::html_with_pipes(source) {
            collect(source, &root, Mark::TagWithPipe, &mut edits);
        }
    }
    edits.sort_by_key(|edit| edit.range.start);
    edits.dedup_by(|first, second| first.range == second.range);
    (apply(source, &edits), work)
}

fn collect<'a>(source: &'a str, node: &Node, mark: Mark, edits: &mut Vec<Edit<'a>>) {
    match (mark, node) {
        (_, Node::Html(html)) => {
            if let Some(range) = syntax::span(node) {
                match mark {
                    Mark::Html => html_marks(source, range, &html.value, edits),
                    Mark::TagWithPipe if html.value.contains('|') => {
                        html_marks(source, range, &html.value, edits);
                    }
                    Mark::CommentBlock => comment_marks(source, range, &html.value, edits),
                    _ => {}
                }
            }
        }
        (Mark::Text, Node::Text(_)) => {
            if let Some(range) = syntax::span(node)
                && source.get(range.clone()).is_some()
            {
                edits.extend(starts(source, range).map(Edit::escape));
            }
        }
        // An autolink's text is its address.
        (_, Node::Link(_)) if !bracketed(source, node) => {}
        _ => {
            let before = edits.len();
            for child in node.children().into_iter().flatten() {
                collect(source, child, mark, edits);
            }
            if edits.len() != before
                && let Some(label) = explicit_label(source, node)
            {
                edits.push(label);
            }
        }
    }
}

fn comment_marks<'a>(source: &str, range: Range<usize>, value: &str, edits: &mut Vec<Edit<'a>>) {
    if value.starts_with("<!--")
        && let Some(at) = source.get(range.clone()).and_then(|body| body.find("-->"))
        && let Some(end) = value.find("-->")
    {
        html_marks(
            source,
            range.start..range.start + at + 3,
            &value[..end + 3],
            edits,
        );
    }
}

fn html_marks<'a>(source: &str, range: Range<usize>, value: &str, edits: &mut Vec<Edit<'a>>) {
    // The node's value omits quote and list prefixes on continued
    // lines. Match its suffix on each line to leave those intact.
    let Some(written) = source.get(range.clone()) else {
        return;
    };
    let mut start = range.start;
    for (raw, value) in written.split_inclusive('\n').zip(value.split('\n')) {
        let raw_line = raw.trim_end_matches(['\r', '\n']);
        if let Some(prefix) = raw_line.strip_suffix(value.trim_end_matches('\r')) {
            edits.extend(
                raw_line[prefix.len()..]
                    .bytes()
                    .enumerate()
                    .filter(|(_, byte)| byte.is_ascii_punctuation())
                    .map(|(at, _)| Edit::escape(start + prefix.len() + at)),
            );
        }
        start += raw.len();
    }
}

/// A shortcut or collapsed link derives its target from the raw label.
/// Keep that identifier explicit when the visible label has been escaped.
fn explicit_label<'a>(source: &'a str, node: &Node) -> Option<Edit<'a>> {
    let Node::LinkReference(link) = node else {
        return None;
    };
    let range = syntax::span(node)?;
    let label = source.get(range.clone())?;
    let suffix = match link.reference_kind {
        ReferenceKind::Shortcut => 0,
        ReferenceKind::Collapsed => 2,
        ReferenceKind::Full => return None,
    };
    let end = range.end - suffix;
    Some(Edit {
        range: end..range.end,
        insert: &label[..label.len() - suffix],
    })
}

fn bracketed(source: &str, node: &Node) -> bool {
    syntax::span(node)
        .and_then(|range| source.get(range))
        .is_some_and(|text| text.starts_with('['))
}

/// Offsets of the unescaped `<`, and of the unescaped `&` that begin
/// something shaped like a reference (`&`, a name or `#` and digits, `;`),
/// in `range` of `source`. A backslash just before the range still escapes
/// its first character.
fn starts(source: &str, range: Range<usize>) -> impl Iterator<Item = usize> + '_ {
    let bytes = source.as_bytes();
    range.filter(move |&at| {
        let marked = match bytes[at] {
            b'<' => true,
            b'&' => reference_shaped(&bytes[at + 1..]),
            _ => false,
        };
        let backslashes = bytes[..at].iter().rev().take_while(|&&b| b == b'\\');
        marked && backslashes.count() % 2 == 0
    })
}

fn reference_shaped(rest: &[u8]) -> bool {
    let body = rest.strip_prefix(b"#").unwrap_or(rest);
    let length = body
        .iter()
        .take(32)
        .take_while(|byte| byte.is_ascii_alphanumeric())
        .count();
    length > 0 && body.get(length) == Some(&b';')
}

fn apply<'a>(source: &'a str, edits: &[Edit<'_>]) -> Cow<'a, str> {
    if edits.is_empty() {
        return Cow::Borrowed(source);
    }
    let mut out = String::with_capacity(source.len() + edits.len());
    let mut from = 0;
    for edit in edits {
        if edit.range.start < from {
            continue;
        }
        out.push_str(&source[from..edit.range.start]);
        out.push_str(edit.insert);
        from = edit.range.end;
    }
    out.push_str(&source[from..]);
    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::source;

    #[test]
    fn a_tag_or_reference_in_text_is_marked_and_code_and_autolinks_are_not() {
        for (written, given) in [
            ("<b>x</b> a < b", "\\<b\\>x\\<\\/b\\> a \\< b"),
            (
                "<!-- c -->\n\n<details>",
                "\\<\\!\\-\\- c \\-\\-\\>\n\n\\<details\\>",
            ),
            ("`<b>` <https://a.test>", "`<b>` <https://a.test>"),
            ("a &amp; b", "a \\&amp; b"),
            ("&#169; &#xA9; &copy;", "\\&#169; \\&#xA9; \\&copy;"),
            ("Tom & Jerry; &;", "Tom & Jerry; &;"),
            ("`&amp;` and\n\n    &amp;", "`&amp;` and\n\n    &amp;"),
            ("already \\&amp;", "already \\&amp;"),
            (
                "[&amp;](https://a.test/?a&amp;b)",
                "[\\&amp;](https://a.test/?a&amp;b)",
            ),
            ("<https://a.test/?a&amp;b>", "<https://a.test/?a&amp;b>"),
            ("| &lt; |\n|---|\n| &gt; |", "| \\&lt; |\n|---|\n| \\&gt; |"),
            ("| <i>x</i> |\n|---|", "| \\<i\\>x\\<\\/i\\> |\n|---|"),
            ("$a &amp; b$", "$a &amp; b$"),
        ] {
            assert_eq!(source(written), given, "{written:?}");
        }
    }
}

#[cfg(test)]
#[test]
fn html_punctuation_is_drawn_as_written() {
    for written in [
        "<!-- **comment** -->",
        "<a title=\"**attribute**\">entry</a>",
        "<a title=\"`backticks` and &#169;\">label</a>",
    ] {
        assert_eq!(super::shown::text(written), format!("{written}\n"));
    }
}

#[cfg(test)]
#[test]
fn multiline_comments_and_pipes_in_attributes_preserve_the_surrounding_markdown() {
    for (written, expected) in [
        (
            "<!-- comment\n\n**inside**\n--> **outside**",
            "<!-- comment\n**inside** --> outside\n",
        ),
        (
            "| <a title=\"**a|b**\">x</a> | **cell** |\n| --- | --- |",
            "<a title=\"**a|b**\">x</a> cell\n\n",
        ),
    ] {
        assert_eq!(super::shown::text(written), expected, "{written:?}");
    }
}

#[cfg(test)]
#[test]
fn marking_a_reference_labels_text_keeps_its_original_identifier() {
    for label in ["[&copy;]", "[&copy;][]", "[<b>][]"] {
        let definition = label.strip_suffix("[]").unwrap_or(label);
        let written = format!("{label}\n\n{definition}: /target");
        let given = source(&written);
        let node = syntax::parse(&given).unwrap();
        let children = node.children().unwrap();
        let link = children[0].children().unwrap().first().unwrap();
        assert!(
            matches!(link, Node::Link(link) if link.url == "/target"),
            "{given}"
        );
        assert_eq!(
            super::shown::text(&written),
            format!("{}\n", &definition[1..definition.len() - 1])
        );
    }
}
