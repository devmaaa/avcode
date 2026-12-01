//! The words a thread or folder row carries in its tooltip and its
//! accessible label: everything the one dense line leaves out.

use crate::sidebar_status::Status;
use crate::thread_index::{FolderRow, ThreadRow};

pub(super) fn thread_tooltip(
    row: &ThreadRow,
    status: Status,
    time: &str,
    waiting: Option<&str>,
    folder_missing: bool,
) -> String {
    let mut tooltip = format!("{}\n{} · {time}", row.labels().description, status.label());
    if row.summary.unread && status != Status::Unread {
        tooltip.push_str(" · Unread");
    }
    if let Some(mode) = waiting {
        tooltip.push_str(&format!("\n{mode} next turn"));
    }
    if let Some(questions) = question_count(row) {
        tooltip.push_str(&format!("\n{questions}"));
    }
    if let Some(step) = row.summary.active_step.as_deref() {
        tooltip.push_str(&format!("\n{}", crate::permission::visible_controls(step)));
    }
    if row.child_needs_attention {
        tooltip.push_str("\nA child thread needs you");
    }
    if folder_missing {
        tooltip.push_str("\nWorking folder missing");
    }
    tooltip
}

pub(super) fn thread_label(
    row: &ThreadRow,
    status: Status,
    waiting: Option<&str>,
    folder_missing: bool,
) -> String {
    let labels = row.labels();
    let mut label = format!("{} · {} · {}", labels.title, labels.detail, status.label());
    if row.summary.unread && status != Status::Unread {
        label.push_str(" · Unread");
    }
    if row.summary.pinned {
        label.push_str(" · Pinned");
    }
    if let Some(mode) = waiting {
        label.push_str(&format!(" · {mode} next turn"));
    }
    if row.depth > 0 {
        label.push_str(&format!(" · Child thread, level {}", row.depth));
    }
    if let Some(parent) = &labels.parent_label {
        label.push_str(" · ");
        label.push_str(parent);
    }
    if let Some(questions) = question_count(row) {
        label.push_str(&format!(" · {questions}"));
    }
    if row.child_needs_attention {
        label.push_str(" · A child thread needs you");
    }
    if folder_missing {
        label.push_str(" · Folder missing");
    }
    label
}

pub(super) fn folder_label(folder: &FolderRow, description: &str, missing: bool) -> String {
    let mut label = format!("{} · {description}", folder.name);
    if missing {
        label.push_str(" · Folder missing");
    }
    if let Some(path) = folder.key.as_deref().filter(|_| folder.context.is_some()) {
        label.push_str(" · ");
        label.push_str(path);
    }
    label
}

fn question_count(row: &ThreadRow) -> Option<String> {
    match row.summary.pending_questions.len() {
        0 => None,
        1 => Some("1 question waiting".into()),
        count => Some(format!("{count} questions waiting")),
    }
}
