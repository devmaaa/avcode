//! Text from the same parsed blocks that the Markdown view renders.

use std::sync::Arc;

use gpui_kit::base::text::editor_host::{BlockNode, Paragraph, parse_markdown};

/// The text a settled Markdown part draws, including custom chart nodes.
pub(crate) fn text(written: &str) -> String {
    let source = super::literal::source(written);
    let extensions = Arc::new(crate::chart::extensions(false).raw_html(false));
    let Ok(blocks) = parse_markdown(&source, extensions) else {
        return String::new();
    };
    let mut out = String::new();
    push_blocks(&blocks, &mut out);
    out
}

fn push_blocks(blocks: &[BlockNode], out: &mut String) {
    for block in blocks {
        let start = out.len();
        match block {
            BlockNode::Root { children, .. } | BlockNode::Blockquote { children, .. } => {
                push_blocks(children, out);
            }
            BlockNode::Surface { children, .. }
            | BlockNode::List { children, .. }
            | BlockNode::ListItem { children, .. } => {
                push_blocks(children, out);
                continue;
            }
            BlockNode::Paragraph(paragraph)
            | BlockNode::Heading {
                children: paragraph,
                ..
            } => push_paragraph(paragraph, out),
            BlockNode::CodeBlock(block) => out.push_str(&block.code()),
            BlockNode::Custom { node, .. } => out.push_str(node.as_text()),
            BlockNode::Table(table) => {
                for row in table.rows() {
                    let mut row = row.peekable();
                    if row.peek().is_none() {
                        continue;
                    }
                    for (index, cell) in row.enumerate() {
                        if index > 0 {
                            out.push(' ');
                        }
                        push_paragraph(cell, out);
                    }
                    out.push('\n');
                }
            }
            _ => {}
        }
        if out.len() > start {
            out.push('\n');
        }
    }
}

fn push_paragraph(paragraph: &Paragraph, out: &mut String) {
    for child in paragraph.children() {
        out.push_str(child.text());
    }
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
