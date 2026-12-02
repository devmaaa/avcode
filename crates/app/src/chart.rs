//! Native GPUI charts rendered from `chart` fenced Markdown blocks.
//!
//! # Chart specification
//!
//! Write a fenced code block with the language tag `chart` containing one JSON object.
//! Unknown fields are ignored. Series colours are chosen from the active theme in order;
//! never supply colours, URLs or scripts.
//!
//! ## Fields
//!
//! - `kind` (required): `"bar"`, `"line"`, `"area"`, `"pie"`, `"donut"`, or `"stats"`.
//! - `title` (optional): short heading drawn above the chart.
//! - `subtitle` (optional): short muted line under the title.
//! - `unit` (optional): unit shown once in the header and hover values (`"s"`, `"ms"`, `"%"`, `"$"`).
//! - `x_title`, `y_title` (optional): short axis titles.
//! - `horizontal` (optional bool, `bar` only): draw horizontal bars; long or dense bar charts
//!   also turn horizontal automatically.
//! - `stacked` (optional bool, `bar` only): stack multiple series instead of grouping them.
//! - `labels` (required for `bar`, `line`, `area`, `pie`, `donut`): non-empty array of strings.
//! - `series` (required for `bar`, `line`, `area`, `pie`, `donut`): 1–12 objects of
//!   `{ "name"?: string, "values": number[] }`. Every value must be finite and every series
//!   must match `labels.len()`. `pie` and `donut` accept one series with non-negative values.
//! - `tiles` (required for `stats`): 1–12 objects of
//!   `{ "label": string, "value": string | number, "change"?: string, "direction"?: "up" | "down" | "flat", "good"?: bool }`.
//!   `direction` draws an arrow; `good` colours the change (true: success, false: danger).
//!
//! ## Bounds
//!
//! - Body at most 16 KiB UTF-8.
//! - At most 12 series; at most 200 points per series (`line`, `area`); at most 40 categories
//!   per series (`bar`); at most 12 slices (`pie`, `donut`); at most 12 tiles (`stats`).
//! - Labels are cut at 16 characters under an axis and 24 beside a bar or in a legend;
//!   the full label is in the hover and in the copied table.
//! - A line chart with more than 200 points is not drawn: the block shows as code with
//!   the reason. A bar chart with more than 12 categories turns horizontal; more than 40
//!   is refused the same way.
//! - Invalid or over-limit blocks render as ordinary code blocks with a quiet reason line.
//!
//! ## Examples (each under 60 tokens)
//!
//! Horizontal bar comparison:
//! ```chart
//! {"kind":"bar","title":"Build times","unit":"s","horizontal":true,"labels":["Cold","Incremental","Cached"],"series":[{"name":"Before","values":[8.4,1.2,0.4]},{"name":"After","values":[3.1,0.6,0.2]}]}
//! ```
//!
//! Multi-series line trend:
//! ```chart
//! {"kind":"line","title":"Frame p95","unit":"ms","labels":["v1","v2","v3","v4"],"series":[{"name":"Stream","values":[14.2,11.6,9.8,7.4]},{"name":"Scroll","values":[6.1,4.8,3.9,3.7]}]}
//! ```
//!
//! Stat tiles row:
//! ```chart
//! {"kind":"stats","tiles":[{"label":"Cold build","value":"3.1 s","change":"-63%","direction":"down","good":true},{"label":"Cache hit","value":"94%","change":"+12%","direction":"up","good":true}]}
//! ```

mod bars;
mod bars_horizontal;
mod bars_vertical;
pub(crate) mod cache;
mod copy;
mod fallback;
mod fence;
mod geometry;
mod header;
mod keys;
mod layout;
mod lines;
mod lines_paint;
mod measure;
mod number;
mod palette;
mod parse;
mod pie;
mod scale;
mod spec;
mod stats;
mod summary;
mod table;
mod view;

use gpui_kit::base::text::MarkdownExtensions;
pub(crate) use view::drawn_text;

/// Register chart parsing and rendering onto a `TextView`'s `MarkdownExtensions`.
///
/// The parser revision stays constant across frames so `TextView` never re-parses
/// settled messages when scrolling or switching `streaming` off.
pub(crate) fn extensions(streaming: bool) -> MarkdownExtensions {
    MarkdownExtensions::default()
        .parser_revision(1)
        .block_parser(view::parse_block)
        .block_renderer(view::BLOCK_NAME, move |node, window, cx| {
            view::render_block(node, streaming, window, cx)
        })
}

/// Replace valid `chart` fences in Markdown with their title and Markdown table for copying.
pub(crate) fn rewrite_markdown_for_copy(markdown: &str) -> String {
    copy::rewrite_markdown_for_copy(markdown)
}
