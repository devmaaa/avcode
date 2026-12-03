use avcode_events::{PermissionResolver, ToolCallUpdate, ToolKind, ToolStatus};

use super::*;

#[test]
fn replay_rebuilds_pending_and_resolved_permissions_in_place() {
    use avcode_events::{PermissionOptionId, PermissionOptionKind};

    let call = ToolCallId::new("edit");
    let id = PermissionId::new("p3");
    let option = PermissionOption {
        id: PermissionOptionId::new("reject"),
        label: "Reject once".into(),
        kind: PermissionOptionKind::RejectOnce,
    };
    let events = [
        ThreadEvent::UserMessage {
            text: "Update the fixture".into(),
        },
        ThreadEvent::ToolCall(ToolCall::new(
            call.clone(),
            "Edit the fixture",
            ToolKind::Edit,
        )),
        ThreadEvent::PermissionRequest {
            target: None,
            id: id.clone(),
            tool_call: call,
            options: vec![option.clone()],
            grant: None,
            subagent: None,
        },
        ThreadEvent::PermissionResolved {
            id: id.clone(),
            outcome: PermissionOutcome::Selected {
                option: option.id.clone(),
            },
            by: PermissionResolver::Person,
        },
        ThreadEvent::TurnEnd {
            failure: None,
            stop_origin: None,
            reason: StopReason::Completed,
            detail: None,
        },
    ];
    let mut thread = thread_from(events[..3].to_vec());
    assert!(matches!(
        &thread.items()[2],
        Item::Permission {
            tool_call: Some(1),
            outcome: None,
            ..
        }
    ));
    assert_eq!(
        thread.apply(&entry(5, events[4].clone())),
        Applied::Gap {
            after: Some(Seq(3))
        }
    );
    for (n, event) in events.iter().enumerate().skip(1) {
        thread.apply(&entry(n as u64 + 1, event.clone()));
    }
    let replayed = thread_from(events.to_vec());
    assert_eq!(thread.items(), replayed.items());
    assert!(!thread.turn_running());
    assert!(matches!(&thread.items()[2], Item::Permission {
        id: request, outcome: Some(PermissionOutcome::Selected { option: selected }), ..
    } if request == &id && selected == &option.id));
}

#[test]
fn applies_thoughts_plan_usage_subagents_and_unknown_events() {
    use avcode_events::{PlanEntryPriority, PlanEntryStatus};

    let plan = |status| ThreadEvent::Plan {
        entries: vec![PlanEntry {
            content: "Read the log".into(),
            priority: PlanEntryPriority::Medium,
            status,
        }],
    };
    let usage = Usage {
        output_tokens: Some(27),
        ..Default::default()
    };
    let thread = thread_from(vec![
        ThreadEvent::UserMessage {
            text: "Check the log".into(),
        },
        ThreadEvent::ThoughtChunk {
            text: "Read".into(),
        },
        ThreadEvent::Unknown,
        ThreadEvent::ThoughtChunk {
            text: " the tail".into(),
        },
        plan(PlanEntryStatus::Pending),
        ThreadEvent::Subagent {
            id: "s".into(),
            status: SubagentStatus::Started,
            title: Some("Check sequence numbers".into()),
            parent: None,
            tool_call: None,
        },
        plan(PlanEntryStatus::Completed),
        ThreadEvent::Subagent {
            id: "s".into(),
            status: SubagentStatus::Completed,
            title: None,
            parent: None,
            tool_call: None,
        },
        ThreadEvent::Usage(usage.clone()),
        ThreadEvent::TurnEnd {
            failure: None,
            stop_origin: None,
            reason: StopReason::Failed,
            detail: Some("Fixture missing".into()),
        },
    ]);
    assert!(matches!(thread.items(), [
        Item::User { .. }, Item::Thought { text }, Item::Plan(entries),
        Item::Subagent { title, status: SubagentStatus::Completed, .. },
        Item::TurnEnd { reason: StopReason::Failed, detail: Some(detail), .. }
    ] if text == "Read the tail" && entries[0].status == PlanEntryStatus::Completed
        && title == "Check sequence numbers" && detail == "Fixture missing"));
    assert_eq!(thread.usage(), Some(&usage));
    assert!(!thread.turn_running());
}

fn entry(seq: u64, event: ThreadEvent) -> ThreadLogEntry {
    ThreadLogEntry {
        seq: Seq(seq),
        time_ms: 0,
        event,
    }
}

fn chunk(text: &str) -> ThreadEvent {
    ThreadEvent::MessageChunk { text: text.into() }
}

fn thread_from(events: Vec<ThreadEvent>) -> Thread {
    let mut thread = Thread::new(ThreadId::new("t"));
    for (n, event) in events.into_iter().enumerate() {
        let applied = thread.apply(&entry(n as u64 + 1, event));
        assert!(!matches!(applied, Applied::Gap { .. }));
    }
    thread
}

#[test]
fn chunks_join_until_something_else_comes_between() {
    let tool = ToolCallId::new("t1");
    let thread = thread_from(vec![
        ThreadEvent::UserMessage { text: "hi".into() },
        chunk("**bo"),
        chunk("ld**"),
        ThreadEvent::ToolCall(ToolCall::new(tool.clone(), "Read", ToolKind::Read)),
        ThreadEvent::ToolCallUpdate(ToolCallUpdate::new(tool).status(ToolStatus::Completed)),
        chunk("after"),
    ]);
    let items = thread.items();
    assert_eq!(items.len(), 4);
    assert_eq!(
        items[1],
        Item::Message {
            text: "**bold**".into()
        }
    );
    assert!(matches!(&items[2], Item::Tool(call) if call.status == ToolStatus::Completed));
    assert_eq!(
        items[3],
        Item::Message {
            text: "after".into()
        }
    );
    assert!(thread.turn_running());
}

#[test]
fn repeats_are_skipped_and_gaps_are_reported() {
    let mut thread = Thread::new(ThreadId::new("t"));
    assert_eq!(thread.apply(&entry(1, chunk("a"))), Applied::Changed(0));
    assert_eq!(thread.apply(&entry(1, chunk("a"))), Applied::Skipped);
    assert_eq!(
        thread.apply(&entry(3, chunk("c"))),
        Applied::Gap {
            after: Some(Seq(1))
        }
    );
    assert_eq!(thread.apply(&entry(2, chunk("b"))), Applied::Changed(0));
    assert_eq!(thread.items(), [Item::Message { text: "ab".into() }]);
}

#[test]
fn a_turn_end_stops_the_turn() {
    let thread = thread_from(vec![
        ThreadEvent::UserMessage { text: "hi".into() },
        ThreadEvent::TurnEnd {
            failure: None,
            stop_origin: None,
            reason: StopReason::Cancelled,
            detail: None,
        },
    ]);
    assert!(!thread.turn_running());
}

#[test]
fn a_turn_that_ends_without_a_reply_keeps_its_end() {
    let end = ThreadEvent::TurnEnd {
        failure: None,
        stop_origin: None,
        reason: StopReason::Completed,
        detail: None,
    };
    let ask = ThreadEvent::UserMessage { text: "?".into() };
    // Nothing after the person's message: the end stays, so an ended turn
    // never reads as one that is still waiting.
    let silent = thread_from(vec![ask.clone(), end.clone()]);
    assert!(matches!(
        silent.items(),
        [Item::User { .. }, Item::TurnEnd { .. }]
    ));
    // A reply says the turn ended; a quiet completed end adds nothing.
    let answered = thread_from(vec![
        ask,
        ThreadEvent::MessageChunk {
            text: "Done.".into(),
        },
        end,
    ]);
    assert!(matches!(
        answered.items(),
        [Item::User { .. }, Item::Message { .. }]
    ));
}
