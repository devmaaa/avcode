//! Tags and character references drawn as written. The view's parser
//! reads `&amp;` as `&`, and would read `<b>` as markup were its HTML
//! constructs on; avcode shows what the model wrote, so each `<` and each
//! reference in text gets a backslash in front of it in the source handed
//! to the view, which draws it literally. Code, math and autolinks are not
//! text and are left alone; the stored source is never changed.

use std::borrow::Cow;

use markdown::mdast::Node;

use super::syntax;

/// `source` as the view is given it: every `<` and character reference in
/// text marked to be drawn as written.
pub(crate) fn source(source: &str) -> Cow<'_, str> {
    if !source.contains(['&', '<']) {
        return Cow::Borrowed(source);
    }
    let marks = syntax::parse(source)
        .map(|root| references(source, &root, 0))
        .unwrap_or_default();
    apply(source, &marks)
}

/// Offsets (plus `base`) of the `<` and of the `&` that would start a
/// character reference in `node`'s text, for a `node` parsed from
/// `source`.
pub(super) fn references(source: &str, node: &Node, base: usize) -> Vec<usize> {
    let mut marks = Vec::new();
    collect(source, node, base, &mut marks);
    marks
}

fn collect(source: &str, node: &Node, base: usize, marks: &mut Vec<usize>) {
    match node {
        Node::Text(_) => {
            if let Some(range) = syntax::span(node)
                && source.get(range.clone()).is_some()
            {
                marks.extend(starts(source, range).map(|at| base + at));
            }
        }
        // An autolink's text is its address, where a backslash would be
        // part of the address.
        Node::Link(_) if !bracketed(source, node) => {}
        _ => {
            for child in node.children().into_iter().flatten() {
                collect(source, child, base, marks);
            }
        }
    }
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
fn starts(source: &str, range: std::ops::Range<usize>) -> impl Iterator<Item = usize> + '_ {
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

/// `source` with a backslash before each offset in `marks` (ascending).
pub(super) fn apply<'a>(source: &'a str, marks: &[usize]) -> Cow<'a, str> {
    if marks.is_empty() {
        return Cow::Borrowed(source);
    }
    let mut out = String::with_capacity(source.len() + marks.len());
    let mut from = 0;
    for &at in marks {
        out.push_str(&source[from..at]);
        out.push('\\');
        from = at;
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
            ("<b>x</b> a < b", "\\<b>x\\</b> a \\< b"),
            ("<!-- c -->\n\n<details>", "\\<!-- c -->\n\n\\<details>"),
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
            ("| <i>x</i> |\n|---|", "| \\<i>x\\</i> |\n|---|"),
            ("$a &amp; b$", "$a &amp; b$"),
        ] {
            assert_eq!(source(written), given, "{written:?}");
        }
    }
}
