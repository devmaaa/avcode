//! The Markdown dialect avcode draws, in one place: GitHub Flavored
//! Markdown with math, and no raw HTML. A tag, a comment or a character
//! reference outside code is text and is drawn as written; nothing in a
//! reply is interpreted as HTML, fetched or run.
//!
//! The view's text view parses with gpui-kit's options and
//! [`MarkdownExtensions::raw_html`] off; the pieces of avcode that read a
//! source themselves (Find's drawn text, the stream's block boundaries,
//! the mend step, the literal references) parse with [`options`].
//!
//! [`MarkdownExtensions::raw_html`]: gpui_kit::base::text::MarkdownExtensions::raw_html

use markdown::ParseOptions;
use markdown::mdast::Node;

/// The constructs the view draws. Character references stay on: the view's
/// parser decodes them, so [`super::literal`] marks each one in the source
/// it hands the view to keep it as written.
pub(super) fn options() -> ParseOptions {
    let mut options = ParseOptions::gfm();
    options.constructs.math_text = true;
    options.constructs.math_flow = true;
    options.constructs.html_flow = false;
    options.constructs.html_text = false;
    options
}

/// The parser's tree, or `None` when it failed. The parser can panic on
/// some inputs; the view then draws the source as plain lines.
pub(super) fn parse(source: &str) -> Option<Node> {
    std::panic::catch_unwind(|| markdown::to_mdast(source, &options()))
        .ok()?
        .ok()
}

/// The byte range a node covers in the source it was parsed from.
pub(super) fn span(node: &Node) -> Option<std::ops::Range<usize>> {
    node.position().map(|at| at.start.offset..at.end.offset)
}
