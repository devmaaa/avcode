//! The text a Markdown source draws, read from the same parser and options
//! the view's text view draws with (the `markdown` crate through gpui-kit),
//! and joined the way the view lays its rendered text out: each block's
//! text ends with a line break, table cells are joined with a space, soft
//! line breaks and runs of spaces fold to one space. Find counts and finds
//! occurrences in this text, so it counts only what is drawn: a link's
//! destination is not, and code, tags, comments and character references
//! are drawn as written (`syntax`). The off-screen checks compare it with
//! the view's own rendered text over generated documents.

use markdown::ParseOptions;
use markdown::mdast::Node;

use super::syntax;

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

/// The view's dialect, reading a character reference as the text it is
/// written as, as the view draws the source `literal` marks.
fn options() -> ParseOptions {
    let mut options = syntax::options();
    options.constructs.character_reference = false;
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
    /// A hard line break.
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
            Node::FootnoteReference(note) => runs.push(Run::Text(format!("[{}]", note.identifier))),
            Node::Image(_) | Node::ImageReference(_) => runs.push(Run::Object),
            _ => {}
        }
    }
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
            (
                "before <!-- needle --> after",
                "before <!-- needle --> after\n",
            ),
            (
                "<span title=\"needle\">x</span>",
                "<span title=\"needle\">x</span>\n",
            ),
            ("<br>", "<br>\n"),
            (
                "[ref]: https://example.test/needle\n\nSee [it][ref].",
                "See it.\n",
            ),
            ("# Title\n\n- one\n- two\n", "Title\none\ntwo\n"),
            ("> quoted\n", "quoted\n\n"),
            ("```rust\nlet x = 1;\n```\n", "let x = 1;\n"),
            ("| a | b |\n|---|---|\n| c | d |\n", "a b\nc d\n\n"),
            ("line  \nbreak", "line\nbreak\n"),
            ("&amp; \\* `x`", "&amp; * x\n"),
        ] {
            assert_eq!(text(source), drawn, "{source:?}");
        }
    }
}
