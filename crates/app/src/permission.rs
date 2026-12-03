//! Wording shared by the permission request, its resolution and clipboard.

use avcode_events::{
    PermissionMode, PermissionOption, PermissionOptionKind, PermissionOutcome, PermissionResolver,
};

use crate::permission_mode;

fn option_label(kind: PermissionOptionKind) -> Option<&'static str> {
    match kind {
        PermissionOptionKind::AllowOnce => Some("Allow once"),
        PermissionOptionKind::AllowAlways => Some("Allow this tool for the rest of this thread"),
        PermissionOptionKind::RejectOnce => Some("Deny once"),
        PermissionOptionKind::RejectAlways => Some("Deny this tool for the rest of this thread"),
        _ => None,
    }
}

pub(crate) const GRANT_REVIEW_HINT: &str = "Covers the rule shown in the review";

pub(crate) fn offered_choices(
    options: &[PermissionOption],
) -> impl Iterator<Item = (&PermissionOption, &'static str)> {
    options.iter().filter_map(|option| {
        let label = match option.kind {
            PermissionOptionKind::AllowAlways => "Allow in thread",
            PermissionOptionKind::RejectAlways => "Deny in thread",
            kind => option_label(kind)?,
        };
        Some((option, label))
    })
}

/// The line that counts the permission requests of a turn refused at once
/// because [`avcode_events::MAX_WAITING_PERMISSIONS`] were waiting.
pub(crate) fn declined_at_limit(count: usize) -> String {
    let limit = avcode_events::MAX_WAITING_PERMISSIONS;
    if count == 1 {
        format!("1 permission request was declined because {limit} were waiting.")
    } else {
        format!("{count} permission requests were declined because {limit} were waiting.")
    }
}

pub(crate) fn resolution(
    outcome: &PermissionOutcome,
    options: &[PermissionOption],
) -> &'static str {
    let option = match outcome {
        PermissionOutcome::Selected { option } => option,
        PermissionOutcome::Cancelled => return "Request cancelled",
        _ => return "Unknown decision",
    };
    match option_kind(option, options) {
        Some(PermissionOptionKind::AllowOnce) => "Allowed once",
        Some(PermissionOptionKind::AllowAlways) => {
            "Chose to allow this tool for the rest of this thread"
        }
        Some(PermissionOptionKind::RejectOnce) => "Denied once",
        Some(PermissionOptionKind::RejectAlways) => {
            "Chose to deny this tool for the rest of this thread"
        }
        _ => "Unknown decision",
    }
}

fn option_kind(
    option: &avcode_events::PermissionOptionId,
    options: &[PermissionOption],
) -> Option<PermissionOptionKind> {
    options
        .iter()
        .find(|choice| choice.id == *option)
        .map(|choice| choice.kind)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AutomaticPermission {
    ByMode {
        mode: PermissionMode,
        allowed: Option<bool>,
    },
    ByGrant {
        allowed: Option<bool>,
    },
    GrantCancelled,
    Unknown,
}

impl AutomaticPermission {
    pub(crate) fn new(
        by: PermissionResolver,
        outcome: &PermissionOutcome,
        options: &[PermissionOption],
        mode: PermissionMode,
    ) -> Option<Self> {
        match by {
            PermissionResolver::Mode => Some(Self::ByMode {
                mode,
                allowed: allowed(outcome, options),
            }),
            PermissionResolver::Grant if *outcome == PermissionOutcome::Cancelled => {
                Some(Self::GrantCancelled)
            }
            PermissionResolver::Grant => Some(Self::ByGrant {
                allowed: allowed(outcome, options),
            }),
            PermissionResolver::Unknown => Some(Self::Unknown),
            PermissionResolver::Person => None,
        }
    }

    pub(crate) fn timeline_line(self, title: Option<&str>, grant: Option<&str>) -> String {
        let Some(title) = title else {
            return self.line(grant);
        };
        let answer = match self {
            Self::ByGrant {
                allowed: Some(true),
            } => "Allowed by your earlier choice".into(),
            Self::GrantCancelled => "Couldn’t apply your earlier choice".into(),
            _ => self.line(grant),
        };
        format!("{answer} · {title}")
    }

    pub(crate) fn line(self, grant: Option<&str>) -> String {
        match self {
            Self::ByMode { mode, allowed } => {
                let mode = permission_mode::label(mode);
                match allowed {
                    Some(true) => format!("Allowed by {mode}"),
                    Some(false) => format!("Refused by {mode}"),
                    None => format!("Answered by {mode}"),
                }
            }
            Self::ByGrant {
                allowed: Some(true),
            } => {
                let subject = grant.unwrap_or("this tool");
                format!("Allowed: you allowed {subject} for the rest of this thread")
            }
            Self::ByGrant {
                allowed: Some(false),
            } => "Refused by your earlier choice".into(),
            Self::ByGrant { allowed: None } => "Answered by your earlier choice".into(),
            Self::GrantCancelled => {
                "Refused: the harness did not offer a way to allow this request".into()
            }
            Self::Unknown => "Permission request answered".into(),
        }
    }
}

/// Whether a known answer allows or refuses the request.
pub(crate) fn allowed(outcome: &PermissionOutcome, options: &[PermissionOption]) -> Option<bool> {
    match outcome {
        PermissionOutcome::Selected { option } => match option_kind(option, options) {
            Some(PermissionOptionKind::AllowOnce | PermissionOptionKind::AllowAlways) => Some(true),
            Some(PermissionOptionKind::RejectOnce | PermissionOptionKind::RejectAlways) => {
                Some(false)
            }
            _ => None,
        },
        PermissionOutcome::Cancelled => Some(false),
        PermissionOutcome::Unknown => None,
    }
}

pub(crate) fn tool_title(items: &[crate::thread::Item], index: Option<usize>) -> Option<&str> {
    let crate::thread::Item::Tool(call) = items.get(index?)? else {
        return None;
    };
    let title = call.title.trim();
    (!title.is_empty()).then_some(title)
}

pub(crate) mod allow_rule;
#[cfg(test)]
mod distinct_tests;
#[cfg(any(test, feature = "snapshots"))]
pub(crate) mod drawn;
#[cfg(test)]
mod drawn_tests;
pub(crate) mod exact;
pub(crate) mod full_input;
mod grant;
mod review;
pub(crate) mod rows;
pub(crate) mod scroll;
#[cfg(test)]
mod seen_tests;
pub(crate) mod selection;
pub(crate) mod subject;
pub(crate) mod value;
mod version;
pub(crate) use review::{
    LaunchContext, ReviewDetails, WITHHELD_OPEN_THREAD, WITHHELD_UNAVAILABLE, input_withheld,
    visible_controls, visible_label,
};

#[cfg(test)]
use review::review_details;

#[cfg(test)]
mod tests {
    use avcode_events::PermissionOptionId;

    use super::*;

    #[test]
    fn permission_review_uses_the_command_even_when_the_title_says_read() {
        let mut call = avcode_events::ToolCall::new(
            avcode_events::ToolCallId::new("run"),
            "Read README",
            avcode_events::ToolKind::Execute,
        );
        call.raw_input =
            Some(serde_json::json!({"command": "printf 'actual command'"}).to_string());
        assert_eq!(
            review_details(Some(&call), None, None).target,
            "printf 'actual command'"
        );
    }

    #[test]
    fn review_uses_the_exact_command_and_folder_from_a_saved_grant() {
        let call = avcode_events::ToolCall::new(
            avcode_events::ToolCallId::new("run"),
            "Check the replay",
            avcode_events::ToolKind::Execute,
        );
        let grant = serde_json::json!([
            "codex-command",
            "/workspace with spaces",
            "printf test\nexit"
        ]);
        let review = review_details(Some(&call), Some(&grant.to_string()), None);
        assert_eq!(review.target, "printf test\nexit");
        assert_eq!(
            review.folder.as_ref().map(|folder| folder.text.as_str()),
            Some("/workspace with spaces")
        );
        assert_eq!(
            review.scope.as_ref().map(|scope| scope.text.as_str()),
            Some(
                "Allow exact command “printf test⟨LF⟩exit” in this thread in folder “/workspace with spaces”"
            )
        );
    }

    #[test]
    fn the_selected_option_is_looked_up_by_id_and_uses_the_thread_scope() {
        let option = PermissionOption {
            id: PermissionOptionId::new("thread"),
            kind: PermissionOptionKind::AllowAlways,
            label: "Always allow".into(),
        };
        assert_eq!(
            option_label(option.kind),
            Some("Allow this tool for the rest of this thread")
        );
        let chosen = PermissionOutcome::Selected {
            option: option.id.clone(),
        };
        assert_eq!(
            resolution(&chosen, &[option]),
            "Chose to allow this tool for the rest of this thread"
        );
        assert_eq!(resolution(&chosen, &[]), "Unknown decision");
        assert_eq!(
            resolution(&PermissionOutcome::Cancelled, &[]),
            "Request cancelled"
        );
    }

    #[test]
    fn buttons_are_only_shown_for_options_the_request_offers() {
        let option = |id: &str, kind| PermissionOption {
            id: PermissionOptionId::new(id),
            kind,
            label: id.into(),
        };
        let mut options = vec![
            option("allow", PermissionOptionKind::AllowOnce),
            option("deny", PermissionOptionKind::RejectOnce),
            option("future", PermissionOptionKind::Unknown),
        ];
        let buttons = |options: &[PermissionOption]| {
            offered_choices(options)
                .map(|(_, label)| label)
                .collect::<Vec<_>>()
        };
        assert_eq!(buttons(&options), ["Allow once", "Deny once"]);
        options.push(option("allow-thread", PermissionOptionKind::AllowAlways));
        assert_eq!(
            buttons(&options),
            ["Allow once", "Deny once", "Allow in thread"]
        );
    }

    #[test]
    fn automatic_timeline_lines_keep_the_tool_title_visible() {
        let grant = AutomaticPermission::ByGrant {
            allowed: Some(true),
        };
        assert_eq!(
            grant.timeline_line(Some("Run project checks"), Some("npm test --workspace=app")),
            "Allowed by your earlier choice · Run project checks"
        );
        let edit = AutomaticPermission::ByMode {
            mode: PermissionMode::AcceptEdits,
            allowed: Some(true),
        };
        assert_eq!(
            edit.timeline_line(Some("Edit the notes"), None),
            "Allowed by Accept edits · Edit the notes"
        );
    }

    #[test]
    fn grant_answers_use_the_kind_of_the_offered_option() {
        let option = PermissionOption {
            id: PermissionOptionId::new("deny"),
            kind: PermissionOptionKind::RejectOnce,
            label: "Deny".into(),
        };
        let chosen = PermissionOutcome::Selected {
            option: option.id.clone(),
        };
        let line = |options: &[PermissionOption]| {
            AutomaticPermission::new(
                PermissionResolver::Grant,
                &chosen,
                options,
                PermissionMode::Ask,
            )
            .unwrap()
            .line(Some("npm test"))
        };
        assert_eq!(line(&[option]), "Refused by your earlier choice");
        assert_eq!(line(&[]), "Answered by your earlier choice");
    }

    #[test]
    fn an_unrecognized_resolver_has_neutral_wording() {
        let answer = AutomaticPermission::new(
            PermissionResolver::Unknown,
            &PermissionOutcome::Unknown,
            &[],
            PermissionMode::Ask,
        );
        assert_eq!(answer.unwrap().line(None), "Permission request answered");
    }

    #[test]
    fn a_mode_answer_uses_the_read_only_label_for_an_unrecognized_effective_mode() {
        let answer = AutomaticPermission::new(
            PermissionResolver::Mode,
            &PermissionOutcome::Cancelled,
            &[],
            PermissionMode::Unknown,
        );
        assert_eq!(answer.unwrap().line(None), "Refused by Read only");
    }
}
