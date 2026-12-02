use avcode_events::{ToolCallContent, ToolCallUpdate, ToolKind, ToolStatus};

use super::*;

#[test]
fn a_new_announcement_preserves_the_old_tool_and_receives_later_updates() {
    let id = ToolCallId::new("tool");
    let announced = ToolCall::new(id.clone(), "Read file", ToolKind::Read);
    let events = [
        ThreadEvent::ToolCallUpdate(
            ToolCallUpdate::new(id.clone())
                .status(ToolStatus::Completed)
                .content(vec![ToolCallContent::Text {
                    text: "result".into(),
                }]),
        ),
        ThreadEvent::ToolCall(announced.clone()),
        ThreadEvent::ToolCall(announced),
        ThreadEvent::ToolCallUpdate(ToolCallUpdate::new(id).status(ToolStatus::InProgress)),
    ];
    let mut live = Thread::new(ThreadId::new("test"));
    for (n, event) in events.iter().enumerate() {
        live.apply(&entry(n, event.clone()));
    }
    let replayed = replay(events);
    assert_eq!(live.items(), replayed.items());
    let [Item::Tool(call), Item::Tool(replacement)] = replayed.items() else {
        panic!("expected both tool calls");
    };
    assert_eq!(call.status, ToolStatus::Completed);
    assert_eq!(replacement.status, ToolStatus::InProgress);
    assert!(replacement.content.is_empty());
    assert_eq!(
        call.content,
        [ToolCallContent::Text {
            text: "result".into()
        }]
    );
}

#[test]
fn an_early_permission_picks_up_the_tool_title_when_creation_arrives() {
    let id = ToolCallId::new("edit");
    let request = ThreadEvent::PermissionRequest {
        target: None,
        id: PermissionId::new("permission"),
        tool_call: id.clone(),
        options: Vec::new(),
        grant: None,
        subagent: None,
    };
    let announcement = ThreadEvent::ToolCall(ToolCall::new(id, "Edit README", ToolKind::Edit));
    let mut live = replay([request.clone()]);
    assert!(matches!(
        live.items()[0],
        Item::Permission {
            tool_call: None,
            ..
        }
    ));
    live.apply(&entry(1, announcement.clone()));
    assert_eq!(live.items(), replay([request, announcement]).items());
    assert!(matches!(
        live.items()[0],
        Item::Permission {
            tool_call: Some(1),
            ..
        }
    ));
    assert_eq!(live.permissions_changed_by(1), &[0]);
}

#[test]
fn late_activity_does_not_restart_a_completed_native_subagent() {
    let subagent = |status, title: Option<&str>| ThreadEvent::Subagent {
        id: "native".into(),
        status,
        title: title.map(str::to_owned),
        parent: None,
        tool_call: None,
    };
    let thread = replay([
        ThreadEvent::UserMessage {
            text: "Investigate".into(),
        },
        subagent(SubagentStatus::Running, Some("Initial")),
        ThreadEvent::TurnEnd {
            failure: None,
            stop_origin: None,
            reason: StopReason::Completed,
            detail: None,
        },
        subagent(SubagentStatus::Completed, Some("Investigated")),
        subagent(SubagentStatus::Running, Some("Stale")),
    ]);
    assert!(!thread.turn_running());
    assert_eq!(thread.items().len(), 2);
    assert!(matches!(
        &thread.items()[1],
        Item::Subagent { status: SubagentStatus::Completed, title, .. } if title == "Investigated"
    ));
}

#[test]
fn every_turn_end_settles_a_native_subagent_that_never_reported_an_end() {
    let running = ThreadEvent::Subagent {
        id: "native".into(),
        status: SubagentStatus::Running,
        title: None,
        parent: None,
        tool_call: None,
    };
    for reason in [
        StopReason::Completed,
        StopReason::Failed,
        StopReason::Cancelled,
        StopReason::Interrupted,
    ] {
        let events = [
            ThreadEvent::UserMessage {
                text: "Investigate".into(),
            },
            running.clone(),
            ThreadEvent::TurnEnd {
                failure: None,
                reason,
                detail: None,
                stop_origin: None,
            },
        ];
        let mut thread = replay(events.clone());
        for late in [false, true] {
            if late {
                thread.apply(&entry(events.len(), running.clone()));
            }
            let state = thread
                .native
                .get("native")
                .expect("native subagent")
                .state();
            assert!(
                !state.ongoing(),
                "{reason:?}, late report {late}: {state:?}"
            );
            assert!(matches!(
                state,
                native::State::Stopped | native::State::Interrupted
            ));
        }
    }
}

#[test]
fn an_unanswered_permission_is_settled_by_a_failed_turn_after_an_unknown_event() {
    let thread = replay([
        ThreadEvent::UserMessage {
            text: "Edit the file".into(),
        },
        ThreadEvent::PermissionRequest {
            target: None,
            id: PermissionId::new("permission"),
            tool_call: ToolCallId::new("tool"),
            options: Vec::new(),
            grant: None,
            subagent: None,
        },
        ThreadEvent::Unknown,
        ThreadEvent::TurnEnd {
            failure: None,
            stop_origin: None,
            reason: StopReason::Failed,
            detail: Some("Harness closed".into()),
        },
    ]);
    assert_eq!(thread.pending_count(), 0);
    assert!(matches!(
        thread.items()[1],
        Item::Permission {
            outcome: Some(PermissionOutcome::Cancelled),
            ..
        }
    ));
}

#[test]
fn one_fenced_answer_spans_a_tool_while_preserving_timeline_order() {
    let opening = "````rust\nlet a = 1;\n";
    let closing = "let b = a + 1;\n````\n";
    let thread = replay([
        ThreadEvent::UserMessage {
            text: "Show the work".into(),
        },
        ThreadEvent::MessageChunk {
            text: opening.into(),
        },
        ThreadEvent::ToolCall(ToolCall::new(
            ToolCallId::new("read"),
            "Read file",
            ToolKind::Read,
        )),
        ThreadEvent::MessageChunk {
            text: closing.into(),
        },
        ThreadEvent::TurnEnd {
            failure: None,
            stop_origin: None,
            reason: StopReason::Completed,
            detail: None,
        },
    ]);
    assert_eq!(thread.timeline.rows(), &[0, 1, 2, 3]);
    assert_eq!(
        thread.answers.display_parts(3, closing),
        ("````rust\n", closing)
    );
    let complete = format!("{opening}{closing}");
    for index in [1, 3] {
        assert_eq!(
            thread.answers.text(index, thread.items()).as_deref(),
            Some(complete.as_str())
        );
    }
    let copied = crate::thread_markdown::thread("Tool between chunks", thread.items());
    assert!(copied.contains(&complete));
    assert_eq!(copied.matches("## Harness").count(), 1);
}

#[test]
fn an_update_to_an_earlier_tool_does_not_split_a_streamed_answer() {
    let id = ToolCallId::new("tool");
    let thread = replay([
        ThreadEvent::ToolCall(ToolCall::new(id.clone(), "Read file", ToolKind::Read)),
        ThreadEvent::MessageChunk {
            text: "first ".into(),
        },
        ThreadEvent::ToolCallUpdate(ToolCallUpdate::new(id).status(ToolStatus::Completed)),
        ThreadEvent::MessageChunk {
            text: "second".into(),
        },
    ]);
    assert!(
        matches!(thread.items(), [Item::Tool(call), Item::Message { text }]
        if call.status == ToolStatus::Completed && text == "first second")
    );
}

#[test]
fn an_old_answer_cannot_close_a_new_permission_with_the_same_label() {
    use avcode_events::{PermissionOptionId, PermissionOptionKind, PermissionResolver};
    let option = PermissionOption {
        id: PermissionOptionId::new("allow"),
        kind: PermissionOptionKind::AllowOnce,
        label: "Allow once".into(),
    };
    let ask = |id| ThreadEvent::PermissionRequest {
        target: None,
        id: PermissionId::new(id),
        tool_call: ToolCallId::new("tool"),
        options: vec![option.clone()],
        grant: None,
        subagent: None,
    };
    let thread = replay([
        ThreadEvent::UserMessage {
            text: "First".into(),
        },
        ask("first"),
        ThreadEvent::TurnEnd {
            failure: None,
            stop_origin: None,
            reason: StopReason::Cancelled,
            detail: None,
        },
        ThreadEvent::UserMessage {
            text: "Second".into(),
        },
        ask("second"),
        ThreadEvent::PermissionResolved {
            id: PermissionId::new("first"),
            outcome: PermissionOutcome::Selected {
                option: option.id.clone(),
            },
            by: PermissionResolver::Person,
        },
    ]);
    assert_eq!(thread.pending_count(), 1);
    assert!(matches!(
        &thread.items()[1],
        Item::Permission {
            outcome: Some(PermissionOutcome::Cancelled),
            ..
        }
    ));
    let pending = thread.pending().next().expect("new decision");
    assert!(
        matches!(&thread.items()[pending], Item::Permission { id, outcome: None, .. }
        if id == &PermissionId::new("second"))
    );
}

fn replay<const N: usize>(events: [ThreadEvent; N]) -> Thread {
    let mut thread = Thread::new(ThreadId::new("test"));
    for (n, event) in events.into_iter().enumerate() {
        thread.apply(&entry(n, event));
    }
    thread
}

fn entry(n: usize, event: ThreadEvent) -> ThreadLogEntry {
    ThreadLogEntry {
        seq: Seq(n as u64 + 1),
        time_ms: n as u64,
        event,
    }
}
