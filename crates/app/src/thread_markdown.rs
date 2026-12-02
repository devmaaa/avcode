//! Copyable Markdown assembled from the thread copy, independent of the list.

use std::fmt::Write as _;

use avcode_events::{ToolCall, ToolCallContent};

use crate::thread::{Item, Thread};
use crate::{diff, permission, thread_status};

pub(crate) fn message(item: &Item) -> Option<&str> {
    match item {
        Item::User { text }
        | Item::Engine { text, .. }
        | Item::Message { text }
        | Item::Thought { text } => Some(text),
        _ => None,
    }
}

pub(crate) fn thread(title: &str, thread: &Thread) -> String {
    let mut markdown = format!("# {title}\n\n");
    let items = thread.items();
    let answers = &thread.answers;
    for (index, item) in items.iter().enumerate() {
        match item {
            Item::User { text } => section(&mut markdown, "You", text),
            Item::Engine { text, .. } => section(&mut markdown, "avcode", text),
            Item::EngineNotice(text) => section(&mut markdown, "avcode", text),
            Item::Delegation(_) | Item::Question { .. } | Item::QuestionNotice(_) => {}
            Item::WorkingFolderRebound(path) => {
                section(&mut markdown, "Working folder changed", path);
            }
            Item::WithdrawnMessage { .. } => {}
            Item::Message { text } if text.is_empty() => {}
            Item::Message { .. } => {
                if !answers.is_continuation(index)
                    && let Some(text) = answers.text(index, items)
                {
                    let text = crate::chart::rewrite_markdown_for_copy(&text);
                    section(&mut markdown, "Harness", &text);
                }
            }
            Item::Thought { text } => section(&mut markdown, "Thought", text),
            Item::Tool(call) => tool(&mut markdown, call),
            Item::Permission {
                tool_call,
                options,
                outcome,
                grant,
                automatic,
                ..
            } => {
                let title = permission::tool_title(items, *tool_call);
                if let Some(automatic) = automatic {
                    let grant = grant.as_deref().map(inline_code);
                    let line = automatic.line(grant.as_deref());
                    if let Some(title) = title {
                        let _ = writeln!(markdown, "{line} · {title}\n");
                    } else {
                        let _ = writeln!(markdown, "{line}\n");
                    }
                } else {
                    let _ = writeln!(markdown, "## Permission request\n");
                    if let Some(title) = title {
                        let _ = writeln!(markdown, "{title}\n");
                    }
                    let decision = outcome.as_ref().map_or("No decision recorded", |outcome| {
                        permission::resolution(outcome, options)
                    });
                    let _ = writeln!(markdown, "{decision}\n");
                }
            }
            Item::PermissionMode(mode) => {
                let _ = writeln!(markdown, "{}\n", mode.line());
            }
            Item::Plan(steps) => plan(&mut markdown, steps),
            Item::Subagent { title, status, .. } => {
                section(
                    &mut markdown,
                    "Native subagent",
                    &format!("{title} · {}", thread_status::subagent_label(*status)),
                );
            }
            Item::HistoryNotice(notice) => section(&mut markdown, "Thread history", &notice.text()),
            Item::HarnessSessionReset => {
                let notice = thread_status::session_reset(false);
                section(
                    &mut markdown,
                    "Harness session",
                    &format!("{}. {}", notice.title, notice.detail),
                );
            }
            Item::ToolServerUnavailable | Item::ToolServerPermissionAllowed(_) => {}
            Item::PermissionsDeclined(count) => {
                let _ = writeln!(markdown, "{}\n", permission::declined_at_limit(*count));
            }
            Item::TurnEnd {
                reason,
                detail,
                stop_origin,
                ..
            } => section(
                &mut markdown,
                crate::conversation::turn::ending(*reason, detail.as_deref()).title,
                stop_origin
                    .and_then(crate::conversation::turn::stop_origin_label)
                    .or(detail.as_deref())
                    .unwrap_or_default(),
            ),
        }
    }
    markdown
}

fn section(markdown: &mut String, label: &str, text: &str) {
    let _ = writeln!(markdown, "## {label}\n\n{text}\n");
}

fn plan(markdown: &mut String, steps: &[avcode_events::PlanEntry]) {
    markdown.push_str("## Plan\n\n");
    for step in steps {
        let marker = if step.status == avcode_events::PlanEntryStatus::Completed {
            'x'
        } else {
            ' '
        };
        let _ = writeln!(markdown, "- [{marker}] {}", step.content);
    }
    markdown.push('\n');
}

fn tool(markdown: &mut String, call: &ToolCall) {
    section(markdown, "Tool call", &call.title);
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

fn inline_code(text: &str) -> String {
    let text = text.replace(['\n', '\r'], " ");
    let delimiter = backticks(&text);
    let pad = if text.starts_with(['`', ' ']) || text.ends_with(['`', ' ']) {
        " "
    } else {
        ""
    };
    format!("{delimiter}{pad}{text}{pad}{delimiter}")
}

fn backticks(text: &str) -> String {
    let longest = text.split(|ch| ch != '`').map(str::len).max().unwrap_or(0);
    "`".repeat(longest + 1)
}

pub(crate) fn fence(markdown: &mut String, language: &str, text: &str) {
    let delimiter = backticks(text);
    let fence = if delimiter.len() < 3 {
        "```"
    } else {
        &delimiter
    };
    let _ = write!(markdown, "{fence}{language}\n{text}");
    if !text.ends_with('\n') {
        markdown.push('\n');
    }
    let _ = writeln!(markdown, "{fence}\n");
}

#[cfg(test)]
mod tests {
    use avcode_events::{ToolCall, ToolCallContent, ToolCallId, ToolKind};

    #[test]
    fn binary_change_paths_are_code_spans() {
        let mut call = ToolCall::new(ToolCallId::new("write"), "Write file", ToolKind::Edit);
        call.content.push(ToolCallContent::BinaryDiff {
            path: "[docs](https://example.test)/`asset`.png".into(),
            operation: None,
            old_size_bytes: None,
            new_size_bytes: Some(1000),
        });
        let mut markdown = String::new();
        super::tool(&mut markdown, &call);
        assert!(markdown.contains("``[docs](https://example.test)/`asset`.png`` · Binary file"));
    }

    #[test]
    fn typed_exit_and_omitted_bytes_win_over_legacy_output() {
        let mut call = ToolCall::new(ToolCallId::new("checks"), "Run checks", ToolKind::Execute);
        call.content = vec![
            ToolCallContent::Terminal {
                output: "first\n".into(),
                exit_code: Some(3),
            },
            ToolCallContent::Text {
                text: "Exit status 3".into(),
            },
            ToolCallContent::Truncated {
                original_bytes: 49000,
                omitted_bytes: Some(32),
            },
        ];
        let mut markdown = String::new();
        super::tool(&mut markdown, &call);
        assert_eq!(markdown.matches("Exit code 3").count(), 1);
        assert!(!markdown.contains("Exit status 3"));
        assert!(markdown.contains("shortened by 32 bytes"));
        if let Some(ToolCallContent::Terminal { exit_code, .. }) = call.content.first_mut() {
            *exit_code = None;
        }
        markdown.clear();
        super::tool(&mut markdown, &call);
        assert!(markdown.contains("Exit status 3"));
    }
}
