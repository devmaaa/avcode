//! Permission requests and questions in the copied text, in the words the
//! conversation uses: a request still waiting is written as waiting, one
//! left when its turn ended says so, and a settled one says how. Each is
//! written with what the person was shown to decide on: a permission's
//! typed target and offered choices, a question's title, header, text and
//! offered options. A question's state is its own: without a saved
//! resolution it is still waiting, whatever its turn did, because a
//! question can outlive its turn.

use std::fmt::Write as _;

use avcode_events::{
    PermissionOption, PermissionOutcome, PermissionTarget, Question, QuestionOutcome,
    QuestionRequest,
};

use super::{Scope, exact, inline_code};
use crate::permission::{self, visible_controls};
use crate::thread::questions::outcome_label;

/// What the person is told while a request waits.
pub(crate) const PERMISSION_WAITING: &str = "Waiting for your decision";
pub(crate) const QUESTION_WAITING: &str = "Waiting for your answer";

pub(super) struct Permission<'a> {
    pub(super) title: Option<&'a str>,
    pub(super) options: &'a [PermissionOption],
    pub(super) outcome: Option<&'a PermissionOutcome>,
    pub(super) grant: Option<&'a str>,
    pub(super) automatic: Option<&'a permission::AutomaticPermission>,
    pub(super) target: Option<&'a PermissionTarget>,
}

pub(super) fn permission(markdown: &mut String, request: &Permission<'_>, scope: Scope) {
    if let Some(automatic) = request.automatic {
        let grant = request.grant.map(inline_code);
        let line = automatic.line(grant.as_deref());
        if let Some(title) = request.title {
            let _ = writeln!(markdown, "{line} · {title}\n");
        } else {
            let _ = writeln!(markdown, "{line}\n");
        }
        return;
    }
    let _ = writeln!(markdown, "{} Permission request\n", scope.heading);
    if let Some(title) = request.title {
        let _ = writeln!(markdown, "{title}\n");
    }
    if let Some(target) = request.target {
        self::target(markdown, target);
    }
    let mut choices = permission::offered_choices(request.options).peekable();
    if choices.peek().is_some() {
        markdown.push_str("Choices offered:\n\n");
        for (_, label) in choices {
            exact::item(markdown, "", label, None);
        }
        markdown.push('\n');
    }
    // As the row says it: a native timeline's request waits until the
    // root settles it; a root one waits while its turn runs.
    let decision = request.outcome.map_or(
        if scope.native || scope.running {
            PERMISSION_WAITING
        } else {
            "Turn ended before a decision"
        },
        |outcome| permission::resolution(outcome, request.options),
    );
    let _ = writeln!(markdown, "{decision}\n");
}

/// The typed target as the harness wrote it, one exact value.
fn target(markdown: &mut String, target: &PermissionTarget) {
    match target {
        PermissionTarget::CommandLine { command } => exact::line(markdown, "Command: ", command),
        PermissionTarget::Path { path } => exact::line(markdown, "Path: ", path),
        PermissionTarget::NetworkHost { host } => exact::line(markdown, "Host: ", host),
        PermissionTarget::Diff { .. } => {
            markdown.push_str("Change: the edit copied with its tool call.\n\n");
        }
        PermissionTarget::Review {
            description,
            scope,
            target: inner,
        } => {
            if let Some(tool) = description.tool() {
                exact::line(markdown, "Tool: ", tool);
            }
            if let Some(scope) = scope {
                exact::line(markdown, "Request details: ", scope);
            }
            if let Some(inner) = inner {
                self::target(markdown, inner);
            }
        }
        PermissionTarget::Unknown => {
            markdown.push_str("Target: of a kind avcode does not know; not included.\n\n");
        }
    }
}

pub(super) fn question(
    markdown: &mut String,
    request: &QuestionRequest,
    outcome: Option<&QuestionOutcome>,
    scope: Scope,
) {
    let _ = writeln!(markdown, "{} Question\n", scope.heading);
    let state = outcome.map_or(QUESTION_WAITING, outcome_label);
    let _ = writeln!(markdown, "{state}\n");
    if let Some(title) = &request.title {
        let _ = writeln!(markdown, "{}\n", visible_controls(title));
    }
    for question in &request.questions {
        asked(markdown, question);
        if let Some(QuestionOutcome::Answered { answers }) = outcome
            && let Some(answer) = answers.iter().find(|answer| answer.key == question.key)
        {
            markdown.push_str("Answer:\n\n");
            for selected in &answer.selected {
                exact::item(markdown, "Chosen: ", selected, None);
            }
            if let Some(text) = &answer.text {
                exact::item(markdown, "Typed: ", text, None);
            }
            markdown.push('\n');
        }
    }
}

/// One question as its card shows it: header, text and the offered options
/// with their descriptions, and whether more than one or a typed answer is
/// taken.
fn asked(markdown: &mut String, question: &Question) {
    if let Some(header) = &question.header {
        let _ = writeln!(markdown, "**{}**\n", visible_controls(header));
    }
    let _ = writeln!(markdown, "{}\n", visible_controls(&question.text));
    for option in &question.options {
        exact::item(markdown, "", &option.label, option.description.as_deref());
    }
    if !question.options.is_empty() {
        markdown.push('\n');
    }
    match (question.multi_select, question.free_text) {
        (true, true) => markdown.push_str("More than one may be chosen, or an answer typed.\n\n"),
        (true, false) => markdown.push_str("More than one may be chosen.\n\n"),
        (false, true) if !question.options.is_empty() => {
            markdown.push_str("An answer may also be typed.\n\n");
        }
        _ => {}
    }
}
