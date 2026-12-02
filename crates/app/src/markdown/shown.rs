//! The text a Markdown source draws, read from the same parser and options
//! the view's text view draws with (the `markdown` crate through gpui-kit),
//! and joined the way the view lays its rendered text out: each block's
//! text ends with a line break, table cells are joined with a space, soft
//! line breaks and runs of spaces fold to one space. Find counts and finds
//! occurrences in this text, so it counts only what is drawn: a link's
//! destination, a comment or a tag's markup is not, and code is drawn as
//! written. The off-screen checks compare it with the view's own rendered
//! text over generated documents.

use markdown::ParseOptions;
use markdown::mdast::Node;

/// The rendered text of `source`, as the view draws it whole.
pub(crate) fn text(source: &str) -> String {
    let mut out = String::new();
    match parse(source) {
        Some(Node::Root(root)) => {
            for block in &root.children {
                push_block(source, block, &mut out);
            }
        }
        _ => plain(source, &mut out),
    }
    out
}

fn options() -> ParseOptions {
    let mut options = ParseOptions::gfm();
    options.constructs.math_text = true;
    options.constructs.math_flow = true;
    options
}

/// The parser's tree, or `None` when it failed. The parser can panic on
/// some inputs; the view then draws the source as plain lines, and so does
/// Find.
fn parse(source: &str) -> Option<Node> {
    std::panic::catch_unwind(|| markdown::to_mdast(source, &options()))
        .ok()?
        .ok()
}

/// Each line as its own line of text, as the view draws a source the
/// parser could not read.
fn plain(source: &str, out: &mut String) {
    let mut runs = Vec::new();
    for (index, line) in source.split('\n').enumerate() {
        if index > 0 {
            runs.push(Run::Break);
        }
        if !line.is_empty() {
            runs.push(Run::Text(fold(line)));
        }
    }
    let start = out.len();
    out.push_str(&normalize(&runs));
    if out.len() > start {
        out.push('\n');
    }
}

fn push_block(source: &str, node: &Node, out: &mut String) {
    let start = out.len();
    match node {
        Node::Root(root) => push_blocks(source, &root.children, out),
        Node::Blockquote(quote) => push_blocks(source, &quote.children, out),
        Node::List(list) => return push_blocks(source, &list.children, out),
        Node::ListItem(item) => return push_blocks(source, &item.children, out),
        Node::Paragraph(paragraph) => out.push_str(&inline_text(source, &paragraph.children)),
        Node::Heading(heading) => out.push_str(&inline_text(source, &heading.children)),
        Node::Table(table) => push_table(source, table, out),
        Node::Code(code) => out.push_str(&code_text(source, node, code)),
        Node::Math(math) => out.push_str(&math.value),
        Node::Html(html) => {
            // Drawn as a nested document: its own block, then this one's end.
            let text = html_block_text(&html.value);
            if !text.is_empty() {
                out.push_str(&text);
                out.push('\n');
            }
        }
        Node::FootnoteDefinition(definition) => {
            out.push_str(&format!("[{}]: ", definition.identifier));
            out.push_str(&inline_text(source, &definition.children));
        }
        _ => {}
    }
    if out.len() > start {
        out.push('\n');
    }
}

fn push_blocks(source: &str, nodes: &[Node], out: &mut String) {
    for node in nodes {
        push_block(source, node, out);
    }
}

fn push_table(source: &str, table: &markdown::mdast::Table, out: &mut String) {
    for row in &table.children {
        let Node::TableRow(row) = row else {
            continue;
        };
        if row.children.is_empty() {
            continue;
        }
        let cells = row.children.iter().take(table.align.len());
        for (index, cell) in cells.enumerate() {
            if index > 0 {
                out.push(' ');
            }
            if let Node::TableCell(cell) = cell {
                out.push_str(&inline_text(source, &cell.children));
            }
        }
        out.push('\n');
    }
}

/// A code block's text: its code, or for a `chart` block what the chart
/// draws in its place.
fn code_text(source: &str, node: &Node, code: &markdown::mdast::Code) -> String {
    if code
        .lang
        .as_deref()
        .is_some_and(|lang| lang.eq_ignore_ascii_case("chart"))
    {
        let block = node
            .position()
            .and_then(|at| source.get(at.start.offset..at.end.offset))
            .unwrap_or_default();
        return crate::chart::drawn_text(&code.value, block);
    }
    code.value.clone()
}

/// One piece of a paragraph's text before white space is settled.
#[derive(Debug)]
enum Run {
    Text(String),
    /// Inline code keeps its white space.
    Code(String),
    /// A hard line break or `<br>`.
    Break,
    /// An image: drawn as an object, no text.
    Object,
}

fn inline_text(source: &str, nodes: &[Node]) -> String {
    let mut runs = Vec::new();
    push_inline(source, nodes, &mut runs);
    normalize(&runs)
}

fn push_inline(source: &str, nodes: &[Node], runs: &mut Vec<Run>) {
    for node in nodes {
        match node {
            Node::Paragraph(paragraph) => push_inline(source, &paragraph.children, runs),
            Node::Text(text) => runs.push(Run::Text(fold(&text.value))),
            Node::Emphasis(node) => push_inline(source, &node.children, runs),
            Node::Strong(node) => push_inline(source, &node.children, runs),
            Node::Delete(node) => push_inline(source, &node.children, runs),
            Node::Link(node) => push_inline(source, &node.children, runs),
            Node::LinkReference(node) => push_inline(source, &node.children, runs),
            Node::InlineCode(code) => runs.push(Run::Code(code.value.clone())),
            Node::Break(_) => runs.push(Run::Break),
            Node::InlineMath(math) => runs.push(Run::Text(
                node.position()
                    .and_then(|at| source.get(at.start.offset..at.end.offset))
                    .map_or_else(|| math.value.clone(), str::to_owned),
            )),
            Node::Html(html) if line_break(&html.value) => runs.push(Run::Break),
            Node::FootnoteReference(note) => runs.push(Run::Text(format!("[{}]", note.identifier))),
            Node::Image(_) | Node::ImageReference(_) => runs.push(Run::Object),
            _ => {}
        }
    }
}

fn line_break(html: &str) -> bool {
    let inner = html.trim().trim_start_matches('<').trim_end_matches('>');
    let inner = inner.trim_end_matches('/').trim();
    inner.eq_ignore_ascii_case("br")
}

/// Soft line breaks become spaces and each run of spaces and tabs one space.
fn fold(text: &str) -> String {
    let text = text.replace("\r\n", " ").replace(['\n', '\r'], " ");
    let mut folded = String::with_capacity(text.len());
    let mut in_space = false;
    for character in text.chars() {
        if matches!(character, ' ' | '\t') {
            if !in_space {
                folded.push(' ');
            }
            in_space = true;
        } else {
            folded.push(character);
            in_space = false;
        }
    }
    folded
}

/// A piece's leading white space is dropped at the start of a line or
/// after white space, so one space stays one space across a dropped
/// comment or tag; inline code keeps its own.
fn normalize(runs: &[Run]) -> String {
    let mut text = String::new();
    let mut line_start = true;
    let mut after_space = false;
    for run in runs {
        let (piece, code) = match run {
            Run::Break => {
                text.push('\n');
                line_start = true;
                after_space = false;
                continue;
            }
            Run::Object => {
                line_start = false;
                after_space = false;
                continue;
            }
            Run::Text(piece) => (piece.as_str(), false),
            Run::Code(piece) => (piece.as_str(), true),
        };
        let piece = if !code && (line_start || after_space) {
            piece.trim_start_matches([' ', '\t'])
        } else {
            piece
        };
        if piece.is_empty() {
            continue;
        }
        line_start = false;
        after_space = piece.ends_with([' ', '\t']);
        text.push_str(piece);
    }
    text
}

/// The text of a raw HTML block as the view's HTML reader draws it: each
/// piece of text between tags and comments, trimmed, with runs of spaces
/// folded and character references read.
fn html_block_text(html: &str) -> String {
    let mut text = String::new();
    let mut piece = String::new();
    let mut rest = html;
    while let Some(open) = rest.find('<') {
        let after = &rest[open..];
        let markup = if after.starts_with("<!--") {
            Some(after.find("-->").map_or(after.len(), |end| end + 3))
        } else if tag_start(after) {
            Some(after.find('>').map_or(after.len(), |end| end + 1))
        } else {
            None
        };
        let Some(end) = markup else {
            // A `<` that opens no tag is text.
            piece.push_str(&rest[..=open]);
            rest = &rest[open + 1..];
            continue;
        };
        piece.push_str(&rest[..open]);
        text.push_str(piece.trim());
        piece.clear();
        rest = &after[end..];
    }
    piece.push_str(rest);
    text.push_str(piece.trim());
    decode_references(&fold_spaces(&text))
}

/// Each run of spaces as one space; tabs stay as they are.
fn fold_spaces(text: &str) -> String {
    let mut folded = String::with_capacity(text.len());
    for character in text.chars() {
        if !(character == ' ' && folded.ends_with(' ')) {
            folded.push(character);
        }
    }
    folded
}

/// Whether `text` starts a start or end tag: `<` or `</` and a letter.
fn tag_start(text: &str) -> bool {
    let name = text.strip_prefix("</").or_else(|| text.strip_prefix('<'));
    name.is_some_and(|name| name.starts_with(|character: char| character.is_ascii_alphabetic()))
}

/// Reads the character references HTML text commonly holds.
fn decode_references(text: &str) -> String {
    let mut decoded = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        decoded.push_str(&rest[..at]);
        let after = &rest[at..];
        let reference = after.find(';').filter(|&end| end <= 10).and_then(|end| {
            let name = &after[1..end];
            let character = match name {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some('\u{a0}'),
                _ => name
                    .strip_prefix("#x")
                    .or_else(|| name.strip_prefix("#X"))
                    .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                    .or_else(|| name.strip_prefix('#').and_then(|dec| dec.parse().ok()))
                    .and_then(char::from_u32),
            };
            character.map(|character| (character, end + 1))
        });
        match reference {
            Some((character, length)) => {
                decoded.push(character);
                rest = &after[length..];
            }
            None => {
                decoded.push('&');
                rest = &after[1..];
            }
        }
    }
    decoded.push_str(rest);
    decoded
}

#[cfg(test)]
mod tests {
    use super::text;

    #[test]
    fn what_markdown_draws_is_the_text_find_reads() {
        for (source, drawn) in [
            ("Plain words.", "Plain words.\n"),
            ("*a*  **b**\nnext", "a b next\n"),
            ("[label](https://example.test/(part)needle)", "label\n"),
            ("``<!-- needle -->``", "<!-- needle -->\n"),
            ("before <!-- needle --> after", "before after\n"),
            ("<span title=\"needle\">x</span>", "x\n"),
            (
                "[ref]: https://example.test/needle\n\nSee [it][ref].",
                "See it.\n",
            ),
            ("# Title\n\n- one\n- two\n", "Title\none\ntwo\n"),
            ("> quoted\n", "quoted\n\n"),
            ("```rust\nlet x = 1;\n```\n", "let x = 1;\n"),
            ("| a | b |\n|---|---|\n| c | d |\n", "a b\nc d\n\n"),
            ("line  \nbreak", "line\nbreak\n"),
            ("&amp; \\* `x`", "& * x\n"),
        ] {
            assert_eq!(text(source), drawn, "{source:?}");
        }
    }
}
