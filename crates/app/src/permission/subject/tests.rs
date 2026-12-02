use std::time::Instant;

use avcode_events::{
    DelegationRequest, DelegationSelection, Diff, Harness, NativeSubagentItem, PermissionMode,
    RequestId, Seq, ThreadEvent, ThreadId, ThreadLogEntry, ToolCallId, ToolCallUpdate,
};

use super::*;
use crate::permission::allow_rule::SETTLING_TIME;
use crate::permission::full_input::Answer;

const ID: &str = "review";

fn apply(thread: &mut Thread, event: ThreadEvent) {
    let seq = thread.last_seq().map_or(Seq::FIRST, Seq::next);
    thread.apply(&ThreadLogEntry {
        seq,
        time_ms: 0,
        event,
    });
}

pub(super) fn waiting(
    call: ToolCall,
    extra: Vec<ThreadEvent>,
    target: Option<PermissionTarget>,
    native: bool,
) -> Thread {
    waiting_with_grant(call, extra, target, native, None)
}

fn waiting_with_grant(
    call: ToolCall,
    extra: Vec<ThreadEvent>,
    target: Option<PermissionTarget>,
    native: bool,
    grant: Option<&str>,
) -> Thread {
    let mut thread = Thread::new(ThreadId::new(ID));
    apply(
        &mut thread,
        ThreadEvent::UserMessage {
            text: "Review".into(),
        },
    );
    let tool_call = call.id.clone();
    let subagent = native.then(|| "native".to_owned());
    let start = match subagent.as_ref() {
        Some(id) => ThreadEvent::NativeSubagentEntry {
            id: id.clone(),
            item: NativeSubagentItem::ToolCall(call),
            owning_turn_start: Some(Seq::FIRST),
        },
        None => ThreadEvent::ToolCall(call),
    };
    apply(&mut thread, start);
    for event in extra {
        apply(&mut thread, event);
    }
    apply(
        &mut thread,
        ThreadEvent::PermissionRequest {
            id: PermissionId::new(ID),
            tool_call,
            options: Vec::new(),
            grant: grant.map(str::to_owned),
            subagent,
            target,
        },
    );
    thread
}

pub(super) fn facts(thread: &Thread, loaded: Option<&FullInput>) -> Review {
    review(thread, &PermissionId::new(ID), History::Current, loaded).unwrap()
}

#[test]
fn required_input_is_checked_against_what_the_review_can_show() {
    use ToolKind::{Edit, Execute, Fetch, Other, Read};
    let host = || {
        Some(PermissionTarget::NetworkHost {
            host: "example.test".into(),
        })
    };
    let path = || {
        Some(PermissionTarget::Path {
            path: "notes.txt".into(),
        })
    };
    let now = Instant::now();
    for (kind, target, raw, blocked) in [
        (Execute, None, None, true),
        (Execute, host(), None, true),
        (
            Execute,
            host(),
            Some(r#"{"command":"curl example.test"}"#),
            false,
        ),
        (Execute, host(), Some("{}"), true),
        (Read, None, None, true),
        (Read, path(), None, false),
        (Edit, path(), None, true),
        (Other, None, None, true),
        (Other, None, Some(r#"{"query":"test"}"#), false),
        (Fetch, host(), None, false),
    ] {
        let mut call = ToolCall::new(ToolCallId::new(ID), "Tool", kind);
        call.raw_input = raw.map(str::to_owned);
        let thread = waiting(call, Vec::new(), target.clone(), false);
        let review = facts(&thread, None);
        assert_eq!(
            review.blocked(
                review.present(None, Presentation::new(true, true), now),
                now + SETTLING_TIME
            ),
            blocked.then_some(Blocked::CallUndescribed),
            "{kind:?} {target:?} {raw:?}"
        );
    }
}

#[test]
fn read_back_keeps_unknown_parts_in_the_allow_decision() {
    let diff = ToolCallContent::Diff(Diff {
        path: "notes.txt".into(),
        old_text: None,
        new_text: "The full edit".into(),
        operation: None,
        unified_patch: None,
    });
    let now = Instant::now();
    for native in [false, true] {
        let mut call = ToolCall::new(ToolCallId::new(ID), "Edit", ToolKind::Edit);
        call.content = vec![ToolCallContent::Truncated {
            original_bytes: 72_000,
            omitted_bytes: None,
        }];
        call.payload.content_at = Some(Seq(2));
        let thread = waiting(call.clone(), Vec::new(), None, native);
        let preview = facts(&thread, None);
        let drawn = preview.present(None, Presentation::new(true, true), now);
        assert_eq!(preview.blocked(drawn, now), Some(Blocked::InputElsewhere));
        let saved = Saved::of(&call).unwrap();
        for content in [
            vec![diff.clone()],
            vec![diff.clone(), ToolCallContent::Unknown],
        ] {
            let unknown = content.len() == 2;
            let mut input = FullInput::new(saved, vec![(RequestId(10), Seq(2))]);
            input.receive(
                Answer {
                    request: RequestId(10),
                    seq: Seq(2),
                    content: Some(content),
                    raw_input: None,
                },
                &call,
            );
            let current = facts(&thread, Some(&input));
            assert!(current.details.target.contains("The full edit"));
            assert_eq!(
                current.blocked(
                    current.present(drawn, Presentation::new(true, true), now),
                    now + SETTLING_TIME
                ),
                unknown.then_some(Blocked::CallUnknown),
                "native={native}"
            );
            assert!(
                current.blocked(drawn, now).is_some(),
                "the preview was never a whole review"
            );
        }
    }
}

#[test]
fn delegation_review_uses_the_assignment_and_cannot_bless_its_preview() {
    let assignment = format!("{}\nEntire assignment ends here", "\u{200b}".repeat(80));
    let now = Instant::now();
    for body in [None, Some(assignment.into_boxed_str())] {
        let mut call = ToolCall::new(ToolCallId::new(ID), "Delegation", ToolKind::Delegate);
        call.content = vec![ToolCallContent::Text {
            text: "Short and misleading preview".into(),
        }];
        let has_assignment = body.is_some();
        let request = DelegationRequest {
            tool_call: call.id.clone(),
            assignment: body,
            selection: DelegationSelection {
                harness: Harness::Codex,
                model: "model".into(),
            },
            requested_mode: PermissionMode::Ask,
            ..Default::default()
        };
        let thread = waiting(
            call,
            vec![ThreadEvent::DelegationRequested(request)],
            None,
            false,
        );
        let review = facts(&thread, None);
        assert!(!review.details.target.contains("misleading"));
        if has_assignment {
            assert!(review.details.target.starts_with('\u{200b}'));
            assert!(
                review
                    .details
                    .target
                    .ends_with("Entire assignment ends here")
            );
            assert_eq!(
                review.blocked(
                    review.present(None, Presentation::new(false, true), now),
                    now
                ),
                Some(Blocked::Shortened)
            );
            assert_eq!(
                review.blocked(
                    review.present(None, Presentation::new(true, true), now),
                    now + SETTLING_TIME
                ),
                None
            );
        } else {
            assert_eq!(
                review.blocked(
                    review.present(None, Presentation::new(true, true), now),
                    now + SETTLING_TIME
                ),
                Some(Blocked::CallUnknown)
            );
        }
    }
}

#[test]
fn a_source_change_invalidates_the_drawn_version_even_with_identical_visible_text() {
    let mut call = ToolCall::new(ToolCallId::new(ID), "Run", ToolKind::Execute);
    call.raw_input = Some(r#"{"command":"test\u200b"}"#.into());
    let mut thread = waiting(call, Vec::new(), None, false);
    let initial = facts(&thread, None);
    let now = Instant::now();
    let drawn = initial.present(None, Presentation::new(true, true), now);
    assert_eq!(initial.blocked(drawn, now + SETTLING_TIME), None);

    let mut update = ToolCallUpdate::new(ToolCallId::new(ID));
    update.raw_input = Some("{\"command\":\"test\u{200b}\"}".into());
    apply(&mut thread, ThreadEvent::ToolCallUpdate(update));
    let current = facts(&thread, None);
    assert_eq!(current.details.target, initial.details.target);
    assert_eq!(current.blocked(drawn, now), Some(Blocked::Changed));
    assert!(
        current
            .present(drawn, Presentation::new(true, true), now)
            .unwrap()
            .changed()
    );
}

#[test]
fn a_reannounced_tool_replaces_its_review_in_root_and_native_timelines() {
    for native in [false, true] {
        let mut call = ToolCall::new(ToolCallId::new(ID), "Run", ToolKind::Execute);
        call.status = avcode_events::ToolStatus::Completed;
        call.raw_input = Some(r#"{"command":"printf old"}"#.into());
        let mut thread = waiting(call.clone(), Vec::new(), None, native);
        let before = facts(&thread, None);
        let now = Instant::now();
        let drawn = before.present(None, Presentation::new(true, true), now);
        call.raw_input = Some(r#"{"command":"printf replacement"}"#.into());
        let event = if native {
            ThreadEvent::NativeSubagentEntry {
                id: "native".into(),
                item: NativeSubagentItem::ToolCall(call),
                owning_turn_start: Some(Seq::FIRST),
            }
        } else {
            ThreadEvent::ToolCall(call)
        };
        apply(&mut thread, event.clone());
        let after = facts(&thread, None);
        assert_eq!(
            after.details.target, "printf replacement",
            "native={native}"
        );
        assert_eq!(after.blocked(drawn, now), Some(Blocked::Changed));
        let drawn_again = after.present(None, Presentation::new(true, true), now);
        apply(&mut thread, event);
        assert_eq!(
            facts(&thread, None).blocked(drawn_again, now),
            Some(Blocked::Changed)
        );
    }
}

#[test]
fn unknown_entries_block_only_an_affected_owner() {
    use avcode_events::NativeSubagentItem::Unknown;
    for (native, owner, blocked) in [
        (false, Some("other"), false),
        (true, Some("other"), false),
        (true, Some("native"), true),
        (false, Some(""), true),
        (true, None, true),
        (false, None, true),
    ] {
        let mut call = ToolCall::new(ToolCallId::new(ID), "Run", ToolKind::Execute);
        call.raw_input = Some(r#"{"command":"printf notes"}"#.into());
        let mut thread = waiting(call, Vec::new(), None, native);
        apply(
            &mut thread,
            owner.map_or(ThreadEvent::Unknown, |id| {
                ThreadEvent::NativeSubagentEntry {
                    id: id.into(),
                    item: Unknown,
                    owning_turn_start: Some(Seq::FIRST),
                }
            }),
        );
        assert_eq!(
            facts(&thread, None).blocked_as(Shown::Whole),
            blocked.then_some(Blocked::CallUnknown),
            "native={native} owner={owner:?}"
        );
    }
}

#[test]
fn a_thread_grant_names_its_key_and_counts_only_other_matching_waiting_requests() {
    use avcode_events::{
        PermissionOption, PermissionOptionId, PermissionOptionKind, PermissionOutcome,
        PermissionResolver,
    };

    let tool = ToolCallId::new(ID);
    let key = "mcp__files__lookup";
    let id = PermissionId::new(ID);
    let mut thread = Thread::new(ThreadId::new(ID));
    let mut call = ToolCall::new(tool.clone(), "Lookup", ToolKind::Other);
    call.raw_input = Some(r#"{"query":"notes"}"#.into());
    apply(&mut thread, ThreadEvent::ToolCall(call));
    for (request, grant, kind) in [
        (ID, key, PermissionOptionKind::AllowAlways),
        ("matching", key, PermissionOptionKind::AllowOnce),
        (
            "another",
            "mcp__other__lookup",
            PermissionOptionKind::AllowOnce,
        ),
        ("refusal-only", key, PermissionOptionKind::RejectOnce),
    ] {
        apply(
            &mut thread,
            ThreadEvent::PermissionRequest {
                id: PermissionId::new(request),
                tool_call: tool.clone(),
                options: vec![PermissionOption {
                    id: PermissionOptionId::new("choice"),
                    label: "Choice".into(),
                    kind,
                }],
                grant: Some(grant.into()),
                subagent: None,
                target: None,
            },
        );
    }
    let report = facts(&thread, None);
    assert_eq!(
        report
            .details
            .scope
            .as_ref()
            .map(|scope| scope.text.as_str()),
        Some(
            "Allow tool “mcp__files__lookup” in this thread · also answers 1 other waiting request"
        )
    );
    let now = Instant::now();
    let presented = report.present(None, Presentation::new(true, true), now);
    apply(
        &mut thread,
        ThreadEvent::PermissionResolved {
            id: PermissionId::new("matching"),
            outcome: PermissionOutcome::Cancelled,
            by: PermissionResolver::Person,
        },
    );
    assert_eq!(thread.other_requests_for_grant(&id, key), 0);
    assert_eq!(
        facts(&thread, None).blocked(presented, now + SETTLING_TIME),
        Some(Blocked::Changed)
    );
}

#[test]
fn changing_only_the_grant_key_invalidates_the_review() {
    let mut call = ToolCall::new(ToolCallId::new(ID), "Run", ToolKind::Execute);
    call.raw_input = Some(r#"{"command":"ls"}"#.into());
    let first = waiting_with_grant(call.clone(), Vec::new(), None, false, Some("Bash ls"));
    let second = waiting_with_grant(call, Vec::new(), None, false, Some("Bash pwd"));
    let now = Instant::now();
    let shown = facts(&first, None).present(None, Presentation::new(true, true), now);
    assert_eq!(
        facts(&second, None).blocked(shown, now + SETTLING_TIME),
        Some(Blocked::Changed),
    );
}
