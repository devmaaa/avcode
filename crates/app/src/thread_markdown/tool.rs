//! A tool call in the copied text.

use std::fmt::Write as _;

use avcode_events::{ToolCall, ToolCallContent};

use super::{fence, inline_code, section};
use crate::diff;

/// A tool call as its card shows it: the title, the status the card states
/// (none once completed), where it acted and what it returned.
pub(super) fn tool(markdown: &mut String, call: &ToolCall, (heading, running): (&str, bool)) {
    section(markdown, heading, "Tool call", &call.title);
    if let Some(status) = crate::tool_card::status_words(call.status, running) {
        let _ = writeln!(
            markdown,
            "{status}
"
        );
    }
    for location in &call.locations {
        let _ = write!(markdown, "- {}", location.path);
        if let Some(line) = location.line {
            let _ = write!(markdown, ":{line}");
        }
        markdown.push('\n');
    }
    if !call.locations.is_empty() {
        markdown.push('\n');
    }
    use crate::tool_card::terminal;
    let exit = terminal::reported_exit(&call.content);
    for (index, detail) in call.content.iter().enumerate() {
        match detail {
            ToolCallContent::Text { text } => {
                if exit.is_some_and(|(_, code)| terminal::legacy_exit(text, code)) {
                    continue;
                }
                let _ = writeln!(markdown, "{text}\n");
            }
            ToolCallContent::Diff(change) => {
                let _ = writeln!(markdown, "{}\n", change.path);
                if let Some(patch) = &change.unified_patch {
                    fence(markdown, "diff", patch);
                } else {
                    let lines = diff::lines(
                        change.old_text.as_deref().unwrap_or_default(),
                        &change.new_text,
                    );
                    fence(markdown, "diff", &diff::patch_body(&lines));
                }
            }
            ToolCallContent::Terminal { output, exit_code } => {
                if !output.is_empty() || exit_code.is_none() {
                    fence(
                        markdown,
                        "text",
                        &crate::markdown::terminal::visible(output),
                    );
                }
                if let Some((_, code)) = exit.filter(|(position, _)| *position == index) {
                    let _ = writeln!(markdown, "{}\n", terminal::exit_label(code));
                }
            }
            ToolCallContent::Truncated {
                original_bytes,
                omitted_bytes,
            } => {
                let _ = writeln!(
                    markdown,
                    "{}\n",
                    shortened(*original_bytes, *omitted_bytes, &call.content[..index])
                );
            }
            ToolCallContent::TerminalOmitted { omitted_bytes } => {
                let _ = writeln!(markdown, "{}\n", terminal_omission(*omitted_bytes));
            }
            ToolCallContent::BinaryDiff {
                path,
                operation,
                old_size_bytes,
                new_size_bytes,
            } => {
                let detail = crate::diff_view::binary_description(
                    operation.as_ref(),
                    (*old_size_bytes, *new_size_bytes),
                );
                let _ = writeln!(markdown, "{} · {detail}\n", inline_code(path));
            }
            ToolCallContent::Unknown => {}
        }
    }
    for (label, text, omitted) in raw_fields(call) {
        if let Some(text) = text {
            let _ = writeln!(markdown, "{label}\n");
            fence(markdown, "json", text);
        } else if let Some(bytes) = omitted {
            let _ = writeln!(markdown, "{label}: {}\n", raw_omission(bytes));
        }
    }
}

/// A raw field too large to keep with the log entry, in plain words.
pub(crate) fn raw_omission(bytes: u64) -> String {
    format!("Too large to keep with the log ({bytes} bytes); not shown.")
}

pub(crate) fn raw_fields(call: &ToolCall) -> [(&'static str, Option<&str>, Option<u64>); 2] {
    [
        (
            "Raw input",
            call.raw_input.as_deref(),
            call.payload.raw_input_bytes,
        ),
        (
            "Raw output",
            call.raw_output.as_deref(),
            call.payload.raw_output_bytes,
        ),
    ]
}

pub(crate) fn terminal_omission(bytes: u64) -> String {
    format!("{bytes} earlier terminal output bytes omitted.")
}

pub(crate) fn shortened(bytes: u64, reported: Option<u64>, kept: &[ToolCallContent]) -> String {
    if let Some(omitted) = reported {
        return format!("Tool content was shortened by {omitted} bytes.");
    }
    // Storage counts the encoded tuple of content, raw input and raw output.
    let retained = serde_json::to_vec(&(kept, Option::<&str>::None, Option::<&str>::None));
    let omitted = retained
        .ok()
        .and_then(|payload| bytes.checked_sub(payload.len() as u64));
    match omitted {
        Some(omitted) if omitted > 0 => format!("Tool content was shortened by {omitted} bytes."),
        _ => format!("Tool content was shortened. The original was {bytes} bytes."),
    }
}
