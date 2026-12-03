use avcode_events::{
    Diff, Location, NativeSubagentItem, PermissionId, PermissionOutcome, PermissionResolver, Seq,
    SubagentStatus, ThreadEvent, ThreadId, ThreadLogEntry, ToolCall, ToolCallContent, ToolCallId,
    ToolCallUpdate, ToolKind, ToolStatus,
};

use super::{Item, State, Thread};

#[test]
fn interleaved_children_reduce_in_order_on_live_and_replay() {
    let events = [
        message("parent "),
        child("first", "a"),
        child("second", "x"),
        child("first", "b"),
        status("first", None, Some("launch"), SubagentStatus::Running),
        tool("launch", None),
        message("answer"),
        child("second", "y"),
        status("first", None, None, SubagentStatus::Completed),
        status("first", None, None, SubagentStatus::Running),
        child("first", "c"),
    ];
    let mut live = Thread::new(ThreadId::new("thread"));
    for (i, event) in events.iter().enumerate() {
        apply(&mut live, i, event.clone());
    }
    let replay = reduce(events);
    assert_eq!(live.items(), replay.items());
    for (id, expected, state) in [
        ("first", "abc", State::Done),
        ("second", "xy", State::Partial),
    ] {
        let agent = live.native.get(id).expect("native subagent");
        let projected = replay.native.get(id).expect("replayed native subagent");
        assert_eq!(
            agent.timeline.items(),
            [Item::Message {
                text: expected.into()
            }]
        );
        assert_eq!(agent.timeline.items(), projected.timeline.items());
        assert_eq!(agent.state(), state);
        assert_eq!(agent.state(), projected.state());
        assert_eq!(live.native.slot(id), replay.native.slot(id));
    }
    assert!(!live.native.get("first").expect("first").partial());
    assert!(live.native.get("second").expect("second").partial());
    assert_eq!(live.native.at(3), &[("first".into(), 0)]);
    let answer: String = live
        .items()
        .iter()
        .filter_map(|item| match item {
            Item::Message { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(answer, "parent answer");
}

#[test]
fn sparse_and_cyclic_lineage_remains_reachable_once_in_log_order() {
    let thread = reduce([
        status("leaf", Some("middle"), None, SubagentStatus::Started),
        status("sibling", Some("middle"), None, SubagentStatus::Started),
        status("root", Some("leaf"), None, SubagentStatus::Started),
        status("middle", Some("root"), None, SubagentStatus::Started),
        status("leaf", None, None, SubagentStatus::Completed),
        status("orphan", Some("missing"), None, SubagentStatus::Running),
    ]);
    assert_eq!(
        thread.native.at(0),
        &[
            ("leaf".into(), 0),
            ("root".into(), 1),
            ("middle".into(), 2),
            ("sibling".into(), 3)
        ]
    );
    assert_eq!(thread.native.at(4), &[("orphan".into(), 0)]);
}

#[test]
fn native_permissions_follow_the_child_call_even_when_a_parent_call_uses_the_same_id() {
    let permission = PermissionId::new("decision");
    let parent = tool("shared", None);
    let request = ThreadEvent::PermissionRequest {
        target: None,
        id: permission.clone(),
        tool_call: ToolCallId::new("shared"),
        options: Vec::new(),
        grant: None,
        subagent: Some("a".into()),
    };
    let mut thread = reduce([parent, request, tool("shared", Some("a"))]);
    let agent = thread.native.get("a").expect("native subagent");
    assert_eq!(agent.state(), State::Waiting);
    assert_eq!(
        agent.timeline.permission_position(&permission),
        Some((0, Some(1)))
    );
    assert_eq!(thread.permission_position(&permission), Some((2, None)));
    apply(
        &mut thread,
        3,
        ThreadEvent::PermissionResolved {
            id: permission,
            outcome: PermissionOutcome::Cancelled,
            by: PermissionResolver::Person,
        },
    );
    assert_eq!(thread.pending_count(), 0);
    let agent = thread.native.get("a").expect("native subagent");
    assert_eq!(agent.timeline.pending_count(), 0);
    assert_eq!(agent.state(), State::Partial);
}

#[test]
fn settled_totals_and_unicode_tail_count_only_this_timeline() {
    let mut call = edit("edit");
    call.status = ToolStatus::Completed;
    call.content.push(ToolCallContent::Diff(Diff {
        operation: None,
        unified_patch: None,
        path: "one.txt".into(),
        old_text: Some("before".into()),
        new_text: "after".into(),
    }));
    call.locations.push(Location {
        path: "one.txt".into(),
        line: None,
    });
    call.locations.push(Location {
        path: "two.txt".into(),
        line: None,
    });
    let mut thread = reduce([
        status("a", None, None, SubagentStatus::Running),
        child("a", &format!("{}\nEnd 🧪 here", "声".repeat(500))),
        native("a", NativeSubagentItem::ToolCall(call)),
        tool("pending", Some("a")),
        tool("outside", None),
    ]);
    let active = thread.native.get("a").expect("working subagent");
    assert_eq!(active.description(), "pending");
    apply(
        &mut thread,
        5,
        native(
            "a",
            NativeSubagentItem::ToolCallUpdate(
                ToolCallUpdate::new(ToolCallId::new("pending")).status(ToolStatus::Failed),
            ),
        ),
    );
    let active = thread.native.get("a").expect("working subagent");
    let tail = active.description();
    assert!(tail.ends_with("End 🧪 here"));
    assert!(tail.chars().count() <= 120);
    apply(
        &mut thread,
        6,
        status("a", None, None, SubagentStatus::Cancelled),
    );
    let settled = thread.native.get("a").expect("stopped subagent");
    assert_eq!(settled.state(), State::Stopped);
    assert_eq!(settled.description(), "2 tools · 2 files changed · 6s");
}

#[test]
fn a_busy_child_leaves_other_timeline_data_and_parent_rows_in_place() {
    let mut thread = reduce([
        message("parent"),
        child("quiet", "settled"),
        child("busy", "a"),
    ]);
    let parent = thread.timeline.rows().as_ptr();
    let quiet = thread
        .native
        .get("quiet")
        .expect("quiet")
        .timeline
        .items()
        .as_ptr();
    for i in 3..2048 {
        assert_eq!(
            apply(&mut thread, i, child("busy", "b")),
            super::Applied::Other
        );
        assert!(thread.native_dirty().is_empty());
    }
    assert_eq!(thread.timeline.rows().as_ptr(), parent);
    assert_eq!(
        thread
            .native
            .get("quiet")
            .expect("quiet")
            .timeline
            .items()
            .as_ptr(),
        quiet
    );
}

#[test]
fn a_native_tool_group_stays_after_the_message_that_preceded_it() {
    let thread = reduce([
        status("a", None, None, SubagentStatus::Running),
        tool("read", Some("a")),
        child("a", "I will update the tests."),
        tool("edit", Some("a")),
        child("a", "One test needs a new assertion."),
    ]);
    let agent = thread.native.get("a").expect("native subagent");
    assert_eq!(agent.timeline.timeline.rows(), [0, 1, 2, 3]);
    assert_eq!(
        agent.timeline.timeline.group(0).expect("first group").items,
        [0]
    );
    assert_eq!(
        agent
            .timeline
            .timeline
            .group(2)
            .expect("second group")
            .items,
        [2]
    );
    assert_eq!(agent.description(), "edit");
}

fn reduce(events: impl IntoIterator<Item = ThreadEvent>) -> Thread {
    let mut thread = Thread::new(ThreadId::new("thread"));
    for (i, event) in events.into_iter().enumerate() {
        apply(&mut thread, i, event);
    }
    thread
}

fn apply(thread: &mut Thread, i: usize, event: ThreadEvent) -> super::Applied {
    thread.apply(&ThreadLogEntry {
        seq: Seq(i as u64 + 1),
        time_ms: 1000 * i as u64,
        event,
    })
}

fn status(
    id: &str,
    parent: Option<&str>,
    launch: Option<&str>,
    status: SubagentStatus,
) -> ThreadEvent {
    ThreadEvent::Subagent {
        id: id.into(),
        status,
        title: Some(id.to_owned()),
        parent: parent.map(str::to_owned),
        tool_call: launch.map(ToolCallId::new),
    }
}

fn edit(id: &str) -> ToolCall {
    ToolCall::new(ToolCallId::new(id), id, ToolKind::Edit)
}

fn tool(id: &str, owner: Option<&str>) -> ThreadEvent {
    owner.map_or_else(
        || ThreadEvent::ToolCall(edit(id)),
        |owner| native(owner, NativeSubagentItem::ToolCall(edit(id))),
    )
}

fn message(text: &str) -> ThreadEvent {
    ThreadEvent::MessageChunk { text: text.into() }
}

fn native(id: &str, item: NativeSubagentItem) -> ThreadEvent {
    ThreadEvent::NativeSubagentEntry {
        owning_turn_start: None,
        id: id.into(),
        item,
    }
}

fn child(id: &str, text: &str) -> ThreadEvent {
    native(id, NativeSubagentItem::MessageChunk { text: text.into() })
}

#[test]
fn late_activity_is_anchored_to_the_original_turn_and_retains_its_gap() {
    use avcode_events::{NativeTimelineGapReason, StopReason};
    let mut thread = Thread::new(ThreadId::new("thread"));
    for (index, event) in [
        ThreadEvent::UserMessage {
            text: "First turn".into(),
        },
        ThreadEvent::TurnEnd {
            failure: None,
            reason: StopReason::Completed,
            detail: None,
            stop_origin: None,
        },
        ThreadEvent::UserMessage {
            text: "Second turn".into(),
        },
        ThreadEvent::NativeSubagentEntry {
            id: "late".into(),
            item: NativeSubagentItem::MessageChunk {
                text: "late reply".into(),
            },
            owning_turn_start: Some(Seq::FIRST),
        },
        ThreadEvent::NativeTimelineGap {
            id: "late".into(),
            reason: NativeTimelineGapReason::OutputLimit,
        },
    ]
    .into_iter()
    .enumerate()
    {
        thread.apply(&ThreadLogEntry {
            seq: Seq(index as u64 + 1),
            time_ms: index as u64,
            event,
        });
    }
    assert_eq!(thread.native.slot("late"), Some(0));
    let child = thread.native.get("late").unwrap();
    assert_eq!(child.gap, Some(NativeTimelineGapReason::OutputLimit));
    assert!(
        child
            .timeline
            .items()
            .iter()
            .any(|item| matches!(item, Item::Message { text } if text == "late reply"))
    );
}

#[test]
fn a_correction_in_a_native_timeline_replaces_the_streamed_answer() {
    let events = [
        native(
            "child",
            NativeSubagentItem::MessageItem {
                id: "answer".into(),
            },
        ),
        child("child", "Result: 4 files"),
        native(
            "child",
            NativeSubagentItem::MessageCorrected {
                id: "answer".into(),
                text: "Result: 3 files".into(),
                continued: false,
            },
        ),
    ];
    let thread = reduce(events);
    let agent = thread.native.get("child").expect("native subagent");
    assert_eq!(
        agent.timeline.items(),
        [Item::Message {
            text: "Result: 3 files".into()
        }]
    );
}
