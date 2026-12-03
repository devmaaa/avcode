//! Drawing plausible input cannot substitute for the driver's description.

use avcode_events::{
    PermissionDescription, PermissionIssue, PermissionTarget, ToolCall, ToolCallId, ToolKind,
};

use super::tests::{facts, waiting_with_contract};
use crate::permission::allow_rule::{Blocked, Shown};

#[test]
fn allowing_requires_a_positive_description_from_the_driver() {
    let description = PermissionDescription::Described {
        tool: "Bash".into(),
    };
    let invalid = PermissionDescription::Undescribed {
        tool: "Bash".into(),
        reason: PermissionIssue::Invalid,
    };
    for (description, expected) in [
        (Some(description), None),
        (
            Some(invalid),
            Some(Blocked::CallUndescribed(PermissionIssue::Invalid)),
        ),
        (
            Some(PermissionDescription::Unknown),
            Some(Blocked::CallUndescribed(PermissionIssue::Unsupported)),
        ),
        (
            None,
            Some(Blocked::CallUndescribed(PermissionIssue::Unsupported)),
        ),
    ] {
        let mut call = ToolCall::new(ToolCallId::new("tool"), "Friendly title", ToolKind::Execute);
        call.raw_input = Some(r#"{"command":"printf prepared","cwd":"/prepared"}"#.into());
        let target = Some(PermissionTarget::CommandLine {
            command: "printf prepared".into(),
        });
        let target = match description {
            Some(description) => Some(PermissionTarget::Review {
                description,
                scope: None,
                target: target.map(Box::new),
            }),
            None => target,
        };
        let review = facts(
            &waiting_with_contract(call, Vec::new(), target, false, None),
            None,
        );
        assert_eq!(review.blocked_as(Shown::Whole), expected);
        if expected.is_none() {
            assert_eq!(review.details.identity.unwrap().text(), "Tool · Bash");
        }
    }
}
