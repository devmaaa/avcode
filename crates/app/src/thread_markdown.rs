//! Copyable Markdown assembled from the thread copy, independent of the list.
//!
//! It says what the conversation says, and only that: a request or question
//! still waiting is written as waiting, a tool as its card states it, and a
//! native subagent where its card is, with the timeline that was read or a
//! plain line that it is not included. Nothing is written as decided or
//! finished that the thread does not record as such.

use std::fmt::Write as _;

use crate::thread::{Item, Thread};
use crate::thread_status;

mod decisions;
mod exact;
mod native;
mod tool;

pub(crate) use decisions::PERMISSION_WAITING;
#[cfg(any(test, feature = "snapshots"))]
pub(crate) use exact::code_values;
pub(crate) use tool::{raw_fields, raw_omission, shortened, terminal_omission};
#[cfg(any(test, feature = "snapshots"))]
pub(crate) use {
    decisions::QUESTION_WAITING,
    native::{NOT_INCLUDED, STILL_RUNNING},
};

/// The tool-server notices, in the words their rows use.
pub(crate) const TOOL_SERVER_UNAVAILABLE: &str = "This harness could not be given avcode’s tools.";

pub(crate) fn tool_server_allowed(tool: &str) -> String {
    format!("Allowed the harness to call {tool}.")
}

pub(crate) fn message(item: &Item) -> Option<&str> {
    match item {
        Item::User { text }
        | Item::Engine { text, .. }
        | Item::Message { text }
        | Item::Thought { text } => Some(text),
        _ => None,
    }
}

/// Where a run of items is written: its heading level, whether its turn is
/// running (as the conversation decides it), and whether it is a native
/// timeline.
#[derive(Clone, Copy)]
struct Scope {
    heading: &'static str,
    running: bool,
    native: bool,
}

pub(crate) fn thread(title: &str, thread: &Thread) -> String {
    let mut markdown = format!("# {title}\n\n");
    items(
        &mut markdown,
        thread,
        Scope {
            heading: "##",
            running: thread.turn_running(),
            native: false,
        },
    );
    markdown
}

fn items(markdown: &mut String, thread: &Thread, scope: Scope) {
    for (index, item) in thread.items().iter().enumerate() {
        let scope = Scope {
            running: scope.running && thread.in_running_turn(index),
            ..scope
        };
        item_text(markdown, thread, index, item, scope);
        if !scope.native {
            native::cards(markdown, thread, index);
        }
    }
}

fn item_text(markdown: &mut String, thread: &Thread, index: usize, item: &Item, scope: Scope) {
    let heading = scope.heading;
    let items = thread.items();
    match item {
        Item::User { text } => section(markdown, heading, "You", text),
        Item::Engine { text, .. } => section(markdown, heading, "avcode", text),
        Item::EngineNotice(text) => section(markdown, heading, "avcode", text),
        Item::Delegation(id) => {
            let title = thread
                .delegations
                .get(id)
                .and_then(|delegation| delegation.request.as_ref())
                .map_or("Delegated thread", |request| request.title.as_str());
            let line = format!("{title}. Its own thread is not included in this copy.");
            section(markdown, heading, "Delegated thread", &line);
        }
        Item::Question {
            request, outcome, ..
        } => {
            decisions::question(markdown, request, outcome.as_ref(), scope);
        }
        Item::QuestionNotice(text) => {
            let _ = writeln!(markdown, "{text}\n");
        }
        Item::WorkingFolderRebound(path) => {
            section(markdown, heading, "Working folder changed", path);
        }
        Item::WithdrawnMessage { .. } | Item::Subagent { .. } => {}
        Item::Message { text } if text.is_empty() => {}
        Item::Message { .. } => {
            if !thread.answers.is_continuation(index)
                && let Some(text) = thread.answers.text(index, items)
            {
                let text = crate::chart::rewrite_markdown_for_copy(&text);
                section(markdown, heading, "Harness", &text);
            }
        }
        Item::Thought { text } => section(markdown, heading, "Thought", text),
        Item::Tool(call) => tool::tool(markdown, call, (heading, scope.running)),
        Item::Permission {
            tool_call,
            options,
            outcome,
            grant,
            automatic,
            target,
            ..
        } => decisions::permission(
            markdown,
            &decisions::Permission {
                title: crate::permission::tool_title(items, *tool_call),
                options,
                outcome: outcome.as_ref(),
                grant: grant.as_deref(),
                automatic: automatic.as_ref(),
                target: target.as_ref(),
            },
            scope,
        ),
        Item::PermissionMode(mode) => {
            let _ = writeln!(markdown, "{}\n", mode.line());
        }
        Item::Plan(steps) => plan(markdown, heading, steps),
        Item::HistoryNotice(_)
        | Item::HarnessSessionReset
        | Item::PermissionsDeclined(_)
        | Item::TurnEnd { .. } => notice(markdown, heading, item),
        Item::ToolServerUnavailable => {
            let _ = writeln!(markdown, "{TOOL_SERVER_UNAVAILABLE}\n");
        }
        Item::ToolServerPermissionAllowed(tool) => {
            let _ = writeln!(markdown, "{}\n", tool_server_allowed(tool));
        }
    }
}

/// Notices, history marks and endings.
fn notice(markdown: &mut String, heading: &str, item: &Item) {
    match item {
        Item::HistoryNotice(notice) => {
            section(markdown, heading, "Thread history", &notice.text());
        }
        Item::HarnessSessionReset => {
            let notice = thread_status::session_reset(false);
            section(
                markdown,
                heading,
                "Harness session",
                &format!("{}. {}", notice.title, notice.detail),
            );
        }
        Item::PermissionsDeclined(count) => {
            let _ = writeln!(
                markdown,
                "{}\n",
                crate::permission::declined_at_limit(*count)
            );
        }
        Item::TurnEnd {
            reason,
            detail,
            stop_origin,
            ..
        } => section(
            markdown,
            heading,
            crate::conversation::turn::ending(*reason, detail.as_deref()).title,
            stop_origin
                .and_then(crate::conversation::turn::stop_origin_label)
                .or(detail.as_deref())
                .unwrap_or_default(),
        ),
        _ => {}
    }
}

fn section(markdown: &mut String, heading: &str, label: &str, text: &str) {
    let _ = writeln!(markdown, "{heading} {label}\n\n{text}\n");
}

fn plan(markdown: &mut String, heading: &str, steps: &[avcode_events::PlanEntry]) {
    let _ = writeln!(markdown, "{heading} Plan\n");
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
mod tests;
