use avcode_events::{
    PermissionMode, PermissionModeCause, PermissionOptionId, PermissionOptionKind,
    PermissionResolver,
};

use super::*;
use crate::thread_markdown;

fn apply(thread: &mut Thread, event: ThreadEvent) -> Applied {
    thread.apply(&ThreadLogEntry {
        seq: thread.last_seq().map_or(Seq::FIRST, Seq::next),
        time_ms: 0,
        event,
    })
}

fn mode(
    requested: PermissionMode,
    effective: PermissionMode,
    cause: PermissionModeCause,
) -> ThreadEvent {
    ThreadEvent::PermissionModeChanged {
        requested,
        effective,
        cause,
    }
}

#[test]
fn the_first_mode_fallback_is_visible_in_the_thread_and_its_copy() {
    let mut thread = Thread::new(ThreadId::new("review"));
    assert_eq!(thread.mode().effective, PermissionMode::Ask);
    assert_eq!(
        apply(
            &mut thread,
            mode(
                PermissionMode::AutoReview,
                PermissionMode::Ask,
                PermissionModeCause::Person
            )
        ),
        Applied::Changed(0),
    );
    assert_eq!(thread.items(), [Item::PermissionMode(thread.mode())]);
    assert_eq!(thread.mode().requested, PermissionMode::AutoReview);
    assert!(
        thread_markdown::thread("Review", thread.items())
            .contains("Permission mode: Ask · you chose Auto review")
    );
}

#[test]
fn a_later_mode_entry_is_visible_even_in_a_log_that_started_before_modes() {
    let mut thread = Thread::new(ThreadId::new("review"));
    apply(
        &mut thread,
        ThreadEvent::UserMessage {
            text: "Review this change".into(),
        },
    );
    apply(
        &mut thread,
        mode(
            PermissionMode::ReadOnly,
            PermissionMode::ReadOnly,
            PermissionModeCause::Person,
        ),
    );
    assert!(
        matches!(thread.items(), [Item::User { .. }, Item::PermissionMode(change)] if change.effective == PermissionMode::ReadOnly)
    );
}

#[test]
fn automatic_answers_keep_the_mode_at_resolution_and_copy_as_compact_lines() {
    let mut thread = Thread::new(ThreadId::new("review"));
    apply(
        &mut thread,
        mode(
            PermissionMode::AcceptEdits,
            PermissionMode::AcceptEdits,
            PermissionModeCause::Person,
        ),
    );
    resolve(
        &mut thread,
        "edit",
        PermissionResolver::Mode,
        PermissionOptionKind::AllowOnce,
        None,
    );
    apply(
        &mut thread,
        mode(
            PermissionMode::ReadOnly,
            PermissionMode::ReadOnly,
            PermissionModeCause::Person,
        ),
    );
    resolve(
        &mut thread,
        "write",
        PermissionResolver::Mode,
        PermissionOptionKind::RejectOnce,
        None,
    );
    apply(
        &mut thread,
        mode(
            PermissionMode::Ask,
            PermissionMode::Ask,
            PermissionModeCause::Person,
        ),
    );
    resolve(
        &mut thread,
        "test",
        PermissionResolver::Grant,
        PermissionOptionKind::AllowOnce,
        Some("npm test"),
    );
    resolve(
        &mut thread,
        "build",
        PermissionResolver::Person,
        PermissionOptionKind::AllowOnce,
        None,
    );

    assert!(matches!(
        thread.items()[0],
        Item::Permission {
            automatic: Some(AutomaticPermission::ByMode {
                mode: PermissionMode::AcceptEdits,
                allowed: Some(true)
            }),
            ..
        }
    ));
    assert!(matches!(&thread.items()[4], Item::Permission {
        automatic: Some(AutomaticPermission::ByGrant { allowed: Some(true) }),
        grant: Some(grant),
        ..
    } if grant == "npm test"));
    let markdown = thread_markdown::thread("Review", thread.items());
    assert!(markdown.contains("Allowed by Accept edits\n\nPermission mode: Read only · you chose"));
    assert!(markdown.contains("Refused by Read only"));
    assert!(markdown.contains("Allowed: you allowed `npm test` for the rest of this thread"));
    assert_eq!(markdown.matches("## Permission request").count(), 1);
    assert!(!markdown.contains("Permission mode: Accept edits"));
}

fn resolve(
    thread: &mut Thread,
    id: &str,
    by: PermissionResolver,
    kind: PermissionOptionKind,
    grant: Option<&str>,
) {
    let id = PermissionId::new(id);
    let option = PermissionOptionId::new("answer");
    let request = ThreadEvent::PermissionRequest {
        target: None,
        id: id.clone(),
        tool_call: ToolCallId::new("tool"),
        options: vec![PermissionOption {
            id: option.clone(),
            label: "Answer".into(),
            kind,
        }],
        grant: grant.map(str::to_owned),
        subagent: None,
    };
    let count = thread.items().len();
    assert_eq!(apply(thread, request), Applied::Changed(count));
    assert_eq!(
        apply(
            thread,
            ThreadEvent::PermissionResolved {
                id,
                outcome: PermissionOutcome::Selected { option },
                by,
            }
        ),
        Applied::Changed(count)
    );
}

#[test]
fn a_waiting_mode_is_a_change_without_a_conversation_item() {
    let mut thread = Thread::new(ThreadId::new("review"));
    assert_eq!(
        apply(
            &mut thread,
            ThreadEvent::PermissionModeWaiting {
                requested: PermissionMode::FullAccess
            }
        ),
        Applied::Other,
    );
    assert_eq!(thread.waiting_mode(), Some(PermissionMode::FullAccess));
    assert!(thread.items().is_empty());
    assert_eq!(thread.mode().effective, PermissionMode::Ask);
}

#[test]
fn every_committed_mode_replaces_a_waiting_choice() {
    let mut thread = Thread::new(ThreadId::new("review"));
    for cause in [
        PermissionModeCause::Person,
        PermissionModeCause::Harness,
        PermissionModeCause::Parent,
    ] {
        for requested in [PermissionMode::AutoReview, PermissionMode::FullAccess] {
            apply(
                &mut thread,
                ThreadEvent::PermissionModeWaiting { requested },
            );
            assert_eq!(thread.waiting_mode(), Some(requested));
        }
        apply(
            &mut thread,
            mode(PermissionMode::Ask, PermissionMode::Ask, cause),
        );
        assert_eq!(thread.waiting_mode(), None);
    }
}

#[test]
fn a_replay_and_live_gap_rebuild_mode_and_permission_answers_the_same_way() {
    use PermissionMode::{AcceptEdits, FullAccess};

    let (entries, option) = permission_log();
    let id = ThreadId::new("review");
    let mut live = Thread::new(id.clone());
    let mut reopened = Thread::new(id);
    apply_entries(&mut live, &entries[..3]);
    assert_eq!(
        live.apply(&entries[5]),
        Applied::Gap {
            after: Some(Seq(3))
        }
    );
    apply_entries(&mut live, &entries[1..7]);
    apply_entries(&mut reopened, &entries[..7]);
    assert_same_projection(&live, &reopened);
    assert_eq!(live.waiting_mode(), Some(FullAccess));
    assert_eq!(live.mode().effective, AcceptEdits);
    assert!(
        matches!(&live.items()[2], Item::Permission { options, automatic: Some(AutomaticPermission::ByMode { mode: AcceptEdits, allowed: Some(true) }), .. }
        if options == &[option])
    );
    let markdown = thread_markdown::thread("Review", live.items());
    assert!(markdown.contains("Allowed by Accept edits · Edit notes"));

    live.apply(&entries[7]);
    reopened.apply(&entries[7]);
    assert_same_projection(&live, &reopened);
    assert_eq!(live.mode().effective, FullAccess);
    assert_eq!(live.waiting_mode(), None);
}

fn assert_same_projection(live: &Thread, replayed: &Thread) {
    assert_eq!(live.items(), replayed.items());
    assert_eq!(live.mode(), replayed.mode());
    assert_eq!(live.waiting_mode(), replayed.waiting_mode());
}

fn permission_log() -> (Vec<ThreadLogEntry>, PermissionOption) {
    use PermissionMode::{AcceptEdits, FullAccess};
    use avcode_events::ToolKind;

    let tool_call = ToolCallId::new("notes");
    let permission = PermissionId::new("edit");
    let option = PermissionOption {
        id: PermissionOptionId::new("allow"),
        kind: PermissionOptionKind::AllowOnce,
        label: "Allow".into(),
    };
    let entries = [
        mode(AcceptEdits, AcceptEdits, PermissionModeCause::Person),
        ThreadEvent::UserMessage {
            text: "Update the notes".into(),
        },
        ThreadEvent::PermissionModeWaiting {
            requested: FullAccess,
        },
        ThreadEvent::ToolCall(ToolCall::new(
            tool_call.clone(),
            "Edit notes",
            ToolKind::Edit,
        )),
        ThreadEvent::PermissionRequest {
            target: None,
            id: permission.clone(),
            tool_call,
            options: vec![option.clone()],
            grant: None,
            subagent: None,
        },
        ThreadEvent::PermissionResolved {
            id: permission,
            outcome: PermissionOutcome::Selected {
                option: option.id.clone(),
            },
            by: PermissionResolver::Mode,
        },
        ThreadEvent::TurnEnd {
            failure: None,
            stop_origin: None,
            reason: StopReason::Completed,
            detail: None,
        },
        mode(FullAccess, FullAccess, PermissionModeCause::Person),
    ]
    .into_iter()
    .enumerate()
    .map(|(index, event)| ThreadLogEntry {
        seq: Seq(index as u64 + 1),
        time_ms: 0,
        event,
    })
    .collect::<Vec<_>>();
    (entries, option)
}

fn apply_entries(thread: &mut Thread, entries: &[ThreadLogEntry]) {
    for entry in entries {
        thread.apply(entry);
    }
}

#[test]
fn requests_declined_at_the_waiting_limit_read_as_one_line_per_turn() {
    let mut thread = Thread::new(ThreadId::new("review"));
    let user = || ThreadEvent::UserMessage {
        text: "Review".into(),
    };
    let declined = |id: &str| ThreadEvent::PermissionDeclinedAtLimit {
        tool_call: ToolCallId::new(id),
        subagent: None,
    };
    apply(&mut thread, user());
    let first = apply(&mut thread, declined("a"));
    apply(&mut thread, ThreadEvent::MessageChunk { text: "…".into() });
    assert_eq!(apply(&mut thread, declined("b")), first, "the same line");
    assert_eq!(
        thread.items().last(),
        Some(&Item::Message { text: "…".into() })
    );
    let Applied::Changed(line) = first else {
        panic!("expected a line");
    };
    assert_eq!(thread.items()[line], Item::PermissionsDeclined(2));
    assert_eq!(
        crate::permission::declined_at_limit(2),
        "2 permission requests were declined because 64 were waiting."
    );
    assert!(
        thread_markdown::thread("Review", thread.items())
            .contains("2 permission requests were declined because 64 were waiting.")
    );
    apply(&mut thread, user());
    apply(&mut thread, declined("c"));
    assert_eq!(thread.items().last(), Some(&Item::PermissionsDeclined(1)));
    assert_eq!(
        crate::permission::declined_at_limit(1),
        "1 permission request was declined because 64 were waiting."
    );
}

#[test]
fn a_stop_requested_for_the_turn_is_known_until_it_ends() {
    let mut thread = Thread::new(ThreadId::new("review"));
    apply(&mut thread, ThreadEvent::TurnStopRequested);
    assert!(!thread.stop_requested(), "no turn runs");
    apply(
        &mut thread,
        ThreadEvent::UserMessage {
            text: "Review".into(),
        },
    );
    assert!(!thread.stop_requested());
    assert_eq!(
        apply(&mut thread, ThreadEvent::TurnStopRequested),
        Applied::Other,
        "no row of its own"
    );
    assert!(thread.stop_requested());
    apply(
        &mut thread,
        ThreadEvent::TurnEnd {
            reason: StopReason::Cancelled,
            failure: None,
            detail: None,
            stop_origin: None,
        },
    );
    assert!(!thread.stop_requested());
}
