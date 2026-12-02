//! Permission requests and questions in the copied text, in the words the
//! conversation uses: a request still waiting is written as waiting, one
//! left when its turn ended says so, and a settled one says how.

use std::fmt::Write as _;

use avcode_events::{PermissionOption, PermissionOutcome, QuestionOutcome, QuestionRequest};

use super::{Scope, inline_code};
use crate::permission::{self, visible_controls};
use crate::thread::questions::{answer_text, outcome_label};

/// What the person is told while a request waits.
pub(crate) const PERMISSION_WAITING: &str = "Waiting for your decision";
pub(crate) const QUESTION_WAITING: &str = "Waiting for your answer";

pub(super) struct Permission<'a> {
    pub(super) title: Option<&'a str>,
    pub(super) options: &'a [PermissionOption],
    pub(super) outcome: Option<&'a PermissionOutcome>,
    pub(super) grant: Option<&'a str>,
    pub(super) automatic: Option<&'a permission::AutomaticPermission>,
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

pub(super) fn question(
    markdown: &mut String,
    request: &QuestionRequest,
    outcome: Option<&QuestionOutcome>,
    scope: Scope,
) {
    let _ = writeln!(markdown, "{} Question\n", scope.heading);
    let state = outcome.map_or(
        if scope.native || scope.running {
            QUESTION_WAITING
        } else {
            "Turn ended before an answer"
        },
        outcome_label,
    );
    let _ = writeln!(markdown, "{state}\n");
    for question in &request.questions {
        let _ = writeln!(markdown, "{}\n", visible_controls(&question.text));
        if let Some(answer) = outcome.and_then(|outcome| answer_text(outcome, Some(&question.key)))
        {
            let _ = writeln!(markdown, "> {answer}\n");
        }
    }
}
