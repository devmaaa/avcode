//! Builds the review and its permission facts together from the loaded thread.

use std::{borrow::Cow, time::Instant};

use avcode_events::{PermissionId, PermissionTarget, Seq, ToolCall, ToolCallContent, ToolKind};

use crate::thread::{Item, Thread};

use super::allow_rule::{Blocked, Call, Facts, Input, Presentation, Presented, Shown, may_allow};
use super::full_input::{FullInput, Saved};
use super::review::{ReviewDetails, delegation_details, review_details};
use super::version::{SourceVersion, Version};

#[cfg(test)]
mod described_tests;
#[cfg(test)]
mod tests;

pub(crate) struct Review {
    pub(crate) details: ReviewDetails,
    pub(crate) kind: Option<ToolKind>,
    pub(crate) other_waiting: usize,
    version: Option<Version>,
    call: Call,
    input: Input,
}

impl Review {
    pub(crate) fn unavailable(title: &str, loading: bool) -> Self {
        let mut details = review_details(None, None, None);
        details.title = Some(super::visible_label(title).into_owned());
        Self {
            details,
            kind: None,
            other_waiting: 0,
            version: None,
            call: if loading {
                Call::Loading
            } else {
                Call::Unknown
            },
            input: Input::Whole,
        }
    }

    pub(crate) fn version(&self) -> Option<Version> {
        self.version
    }

    /// Reading the saved original replaces the text without changing the
    /// immutable input that the harness asked the person to review.
    pub(crate) fn source_version(&self) -> Option<SourceVersion> {
        Some(SourceVersion {
            request: self.version()?,
            read_back: self.input == Input::ReadBack,
        })
    }

    pub(crate) fn blocked(&self, shown: Option<Presented>, now: Instant) -> Option<Blocked> {
        self.blocked_as(Presented::shown(shown, self.version, now))
    }

    pub(crate) fn blocked_as(&self, shown: Shown) -> Option<Blocked> {
        may_allow(Facts {
            call: self.call,
            input: self.input,
            shown,
        })
        .err()
    }

    pub(crate) fn present(
        &self,
        previous: Option<Presented>,
        presentation: Presentation,
        now: Instant,
    ) -> Option<Presented> {
        Some(Presented::new(
            self.version?,
            previous,
            presentation,
            self.call == Call::Loaded && matches!(self.input, Input::Whole | Input::ReadBack),
            now,
        ))
    }
}

/// Whether replay can still change the thread's account of the request.
#[derive(Clone, Copy)]
pub(crate) enum History {
    Current,
    Unavailable,
}

/// Build the exact material to display and classify the same material. A
/// read-back replaces only the fields it restored. A delegated launch is
/// described by its request event, which carries the actual assignment.
#[cfg(test)]
pub(crate) fn review(
    thread: &Thread,
    id: &PermissionId,
    history: History,
    loaded: Option<&FullInput>,
) -> Option<Review> {
    review_evidence(thread, id, history, loaded, None)
}

pub(crate) fn review_evidence(
    thread: &Thread,
    id: &PermissionId,
    history: History,
    loaded: Option<&FullInput>,
    authority: Option<(Seq, usize)>,
) -> Option<Review> {
    let Item::Permission {
        grant,
        target,
        options,
        subagent,
        ..
    } = thread.pending_permission(id)?
    else {
        return None;
    };
    let tool = thread.permission_tool_version(id);
    let preview = tool.map(|(_, call)| call);
    let (call, input) = full_call(preview, loaded);
    let call = call.as_deref();
    let delegation = call
        .filter(|call| call.kind == ToolKind::Delegate && subagent.is_none())
        .and_then(|call| thread.delegations.for_tool(&call.id));
    let mut details = if call.is_some_and(|call| call.kind == ToolKind::Delegate) {
        delegation
            .and_then(|card| delegation_details(card, grant.as_deref()))
            .unwrap_or_else(|| review_details(None, None, None))
    } else {
        review_details(call, grant.as_deref(), target.as_ref())
    };
    let waiting = authority.map_or_else(
        || {
            grant
                .as_deref()
                .map_or(0, |key| thread.other_requests_for_grant(id, key))
        },
        |(_, waiting)| waiting,
    );
    if let Some(key) = grant {
        details.scope = Some(super::grant::scope(key).words(waiting));
    }
    let requester = subagent.as_deref().map(|id| {
        thread
            .native
            .get(id)
            .map_or(id, |agent| agent.title.as_str())
    });
    details.requester = requester.map(|title| super::visible_label(title).into_owned());
    let assignment = delegation.and_then(|card| card.request.as_ref());
    // The source digest includes immutable saved-entry references. Formatting
    // can make distinct inputs look the same, such as equivalent JSON strings.
    let version = Version::of(&(
        authority,
        tool.map(|(position, call)| {
            (
                position,
                &call.id,
                call.kind,
                &call.title,
                &call.raw_input,
                &call.content,
                &call.locations,
                call.payload.raw_input_bytes,
                call.payload.raw_input_at,
                call.payload.content_at,
            )
        }),
        assignment,
        delegation.map(|card| (card.link.as_ref(), card.parent_mode)),
        grant,
        waiting,
        target,
        options,
        (subagent, requester),
    ));
    let call_fact = match history {
        History::Unavailable => Call::Unknown,
        History::Current if thread.permission_call_gap(id) || version.is_none() => Call::Unknown,
        History::Current => match call {
            Some(call) if call.kind == ToolKind::Delegate => {
                if assignment.is_some_and(complete_assignment) && delegation_preview(call) {
                    Call::Loaded
                } else {
                    Call::Unknown
                }
            }
            Some(call) => call_fact(call, target.as_ref(), input),
            None => Call::Unknown,
        },
    };
    Some(Review {
        details: ReviewDetails {
            withheld: match input {
                Input::Unavailable => Some(super::WITHHELD_UNAVAILABLE),
                Input::Loading => Some(super::review::WITHHELD_LOADING),
                Input::Elsewhere => Some(super::WITHHELD_OPEN_THREAD),
                Input::Whole | Input::ReadBack => None,
            },
            ..details
        },
        kind: call.map(|call| call.kind),
        other_waiting: waiting,
        version,
        call: call_fact,
        input,
    })
}

fn full_call<'a>(
    call: Option<&'a ToolCall>,
    loaded: Option<&'a FullInput>,
) -> (Option<Cow<'a, ToolCall>>, Input) {
    let Some(call) = call else {
        return (None, Input::Whole);
    };
    if !super::input_withheld(call) {
        return (Some(Cow::Borrowed(call)), Input::Whole);
    }
    let Some(saved) = Saved::of(call) else {
        return (Some(Cow::Borrowed(call)), Input::Unavailable);
    };
    let Some(loaded) = loaded.filter(|loaded| loaded.reads(saved)) else {
        return (Some(Cow::Borrowed(call)), Input::Elsewhere);
    };
    if let Some(full) = loaded.completed_call(call) {
        return (Some(Cow::Owned(full)), Input::ReadBack);
    }
    let input = if loaded.loading() {
        Input::Loading
    } else {
        Input::Unavailable
    };
    (Some(Cow::Borrowed(call)), input)
}

fn has_text(value: &str) -> bool {
    !value.trim().is_empty() && value.trim() != "null"
}

fn readable(call: &ToolCall) -> bool {
    call.content.iter().all(|part| match part {
        ToolCallContent::Unknown | ToolCallContent::BinaryDiff { .. } => false,
        ToolCallContent::Diff(diff) => {
            has_text(&diff.path) && diff.operation != Some(avcode_events::DiffOperation::Unknown)
        }
        _ => true,
    })
}

fn delegation_preview(call: &ToolCall) -> bool {
    call.raw_input.is_none()
        && call.content.iter().all(|part| {
            matches!(
                part,
                ToolCallContent::Text { .. } | ToolCallContent::Truncated { .. }
            )
        })
}

fn complete_assignment(request: &avcode_events::DelegationRequest) -> bool {
    request
        .assignment
        .as_deref()
        .is_some_and(|text| !text.trim().is_empty())
        && request.selection.harness != avcode_events::Harness::Unknown
        && has_text(&request.selection.model)
        && request.effective_mode.unwrap_or(request.requested_mode)
            != avcode_events::PermissionMode::Unknown
}

/// Whether the loaded call says what will run. Every harness and action
/// kind's required fields are decided here; anything else is undescribed.
fn call_fact(call: &ToolCall, target: Option<&PermissionTarget>, input: Input) -> Call {
    if !readable(call) {
        return Call::Unknown;
    }
    if matches!(
        input,
        Input::Loading | Input::Unavailable | Input::Elsewhere
    ) {
        return Call::Loaded;
    }
    let raw = call
        .raw_input
        .as_deref()
        .filter(|raw| has_text(raw) && !matches!(raw.trim(), "{}" | "[]"));
    // A command runs only what its command line says: a working folder,
    // an environment or other scope alone never describes it.
    if call.kind == ToolKind::Execute {
        // A network approval grants its host; the raw input shows the
        // rest of its scope.
        let typed = match target {
            Some(PermissionTarget::CommandLine { command }) => has_text(command),
            Some(PermissionTarget::NetworkHost { host }) => has_text(host) && raw.is_some(),
            _ => false,
        };
        return if typed || raw.is_some_and(raw_command) {
            Call::Loaded
        } else {
            Call::Undescribed
        };
    }
    if raw.is_some() {
        return Call::Loaded;
    }
    let paths = call
        .locations
        .iter()
        .any(|location| has_text(&location.path));
    let typed_path = matches!(target, Some(PermissionTarget::Path { path }) if has_text(path));
    let diff = call
        .content
        .iter()
        .any(|part| matches!(part, ToolCallContent::Diff(_)));
    let complete = match call.kind {
        ToolKind::Execute => {
            matches!(target, Some(PermissionTarget::CommandLine { command }) if has_text(command))
        }
        ToolKind::Read | ToolKind::Delete | ToolKind::Search => paths || typed_path,
        ToolKind::Edit => diff,
        ToolKind::Move => {
            diff || call
                .locations
                .iter()
                .filter(|location| has_text(&location.path))
                .take(2)
                .count()
                == 2
        }
        ToolKind::Fetch => {
            matches!(target, Some(PermissionTarget::NetworkHost { host }) if has_text(host))
        }
        _ => false,
    };
    if complete {
        Call::Loaded
    } else {
        Call::Undescribed
    }
}

/// Raw command input that names the command line: a JSON string, or an
/// object with a non-empty command under one of the keys the drivers pass
/// (Claude's `command`, ACP's `command`/`commandLine`/`command_line`/
/// `CommandLine`, an argument list, Codex's `command`). Codex's `kind` must
/// be absent or `command`: input written to a running terminal, or a kind
/// avcode does not know, is not a described command.
fn raw_command(raw: &str) -> bool {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(raw) else {
        return false;
    };
    let named = |value: &serde_json::Value| match value {
        serde_json::Value::String(text) => has_text(text),
        serde_json::Value::Array(parts) => {
            !parts.is_empty()
                && parts.iter().all(serde_json::Value::is_string)
                && parts.iter().any(|part| part.as_str().is_some_and(has_text))
        }
        _ => false,
    };
    match &value {
        serde_json::Value::String(_) => named(&value),
        serde_json::Value::Object(fields) => {
            let command_kind = match fields.get("kind") {
                None | Some(serde_json::Value::Null) => true,
                Some(kind) => kind.as_str() == Some("command"),
            };
            command_kind
                && [
                    "command",
                    "cmd",
                    "commandLine",
                    "command_line",
                    "CommandLine",
                ]
                .iter()
                .any(|key| fields.get(*key).is_some_and(named))
        }
        _ => false,
    }
}
