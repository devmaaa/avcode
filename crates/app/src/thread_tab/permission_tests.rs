//! The thread tab's facts for the permission rule, on paged replay.

use avcode_events::{
    DriverSpec, PermissionId, PermissionOption, PermissionOptionId, PermissionOptionKind,
    PermissionTarget, RequestId, Seq, ThreadEvent, ThreadId, ThreadInfo, ThreadLogEntry,
    ThreadLogPage, ToolCall, ToolCallId, ToolKind, ToolPayload,
};

use super::{PageKind, ThreadTab};
use crate::permission::allow_rule::{Blocked, Shown};

fn entry(seq: u64, event: ThreadEvent) -> ThreadLogEntry {
    ThreadLogEntry {
        seq: Seq(seq),
        time_ms: seq * 10,
        event,
    }
}

fn request(seq: u64) -> ThreadLogEntry {
    let option = |id: &str, kind| PermissionOption {
        id: PermissionOptionId::new(id),
        label: id.into(),
        kind,
    };
    entry(
        seq,
        ThreadEvent::PermissionRequest {
            id: PermissionId::new("write"),
            tool_call: ToolCallId::new("write"),
            options: vec![
                option("allow", PermissionOptionKind::AllowOnce),
                option("deny", PermissionOptionKind::RejectOnce),
            ],
            grant: None,
            subagent: None,
            // A short typed path: the strip could show it on one line.
            target: Some(PermissionTarget::Path {
                path: "a.rs".into(),
            }),
        },
    )
}

/// The write whose input was left out of its log entry for size.
fn omitted_call(seq: u64) -> ThreadLogEntry {
    let mut call = ToolCall::new(ToolCallId::new("write"), "Write a.rs", ToolKind::Edit);
    call.payload = ToolPayload {
        raw_input_bytes: Some(70_000),
        raw_input_at: Some(Seq(seq)),
        ..ToolPayload::default()
    };
    entry(seq, ThreadEvent::ToolCall(call))
}

fn page(entries: Vec<ThreadLogEntry>, older_before: Option<u64>) -> ThreadLogPage {
    ThreadLogPage {
        entries,
        older_before: older_before.map(Seq),
        turn_started_before: older_before.map(|_| Seq(1)),
        turn_open_after: Some(Seq(1)),
        gaps: Vec::new(),
    }
}

fn tab() -> ThreadTab {
    ThreadTab::new(
        ThreadInfo {
            id: ThreadId::new("paged"),
            parent: None,
            driver: DriverSpec::Scripted {
                script: "permission".into(),
            },
        },
        false,
    )
}

fn blocked(tab: &ThreadTab) -> Option<Blocked> {
    tab.permission_review(&PermissionId::new("write"))
        .unwrap()
        .blocked_as(Shown::Whole)
}

#[test]
fn a_request_whose_call_is_in_an_unloaded_page_cannot_be_allowed() {
    let mut tab = tab();
    tab.prepare_page(RequestId(1), PageKind::Newest);
    tab.receive_page(Some(RequestId(1)), page(vec![request(3)], Some(3)), |_| {});
    let id = PermissionId::new("write");
    assert!(tab.running());
    assert!(tab.permission_needs_history(&id));
    assert_eq!(blocked(&tab), Some(Blocked::CallLoading));

    tab.prepare_page(RequestId(2), PageKind::Older);
    tab.receive_page(
        Some(RequestId(2)),
        page(
            vec![
                entry(1, ThreadEvent::UserMessage { text: "Go".into() }),
                omitted_call(2),
            ],
            None,
        ),
        |_| {},
    );
    assert!(!tab.permission_needs_history(&id));
    // Loaded, but its input still has to be read back before Allow.
    assert_eq!(blocked(&tab), Some(Blocked::InputElsewhere));
}

#[test]
fn a_call_absent_from_the_whole_log_or_behind_a_gap_is_unknown() {
    let mut tab = tab();
    tab.apply_live(
        &entry(1, ThreadEvent::UserMessage { text: "Go".into() }),
        |_| {},
    );
    tab.apply_live(&request(2), |_| {});
    assert_eq!(blocked(&tab), Some(Blocked::CallUnknown));

    let mut tab = self::tab();
    let mut call = ToolCall::new(ToolCallId::new("write"), "Write a.rs", ToolKind::Edit);
    call.raw_input = Some(r#"{"file_path":"a.rs","content":"done"}"#.into());
    for event in [
        ThreadEvent::UserMessage { text: "Go".into() },
        ThreadEvent::ToolCall(call),
    ]
    .into_iter()
    .enumerate()
    .map(|(index, event)| entry(index as u64 + 1, event))
    {
        tab.apply_live(&event, |_| {});
    }
    tab.apply_live(&request(3), |_| {});
    assert_eq!(blocked(&tab), None);
    let id = PermissionId::new("write");
    assert_eq!(
        tab.permission_review(&id)
            .unwrap()
            .blocked_as(Shown::Shortened),
        Some(Blocked::Shortened)
    );
    assert_eq!(
        tab.permission_review(&id).unwrap().blocked_as(Shown::No),
        Some(Blocked::NotShown)
    );
    // An update of the call could be in an entry that cannot be read.
    tab.apply_live(&entry(4, ThreadEvent::LogEntryUnreadable), |_| {});
    assert_eq!(blocked(&tab), Some(Blocked::CallUnknown));
}

#[test]
fn a_seen_request_waits_for_an_observed_forward_gap() {
    for (native, delegated) in [(false, false), (true, false), (false, true)] {
        let mut tab = tab();
        if delegated {
            tab.info.parent = Some(ThreadId::new("parent"));
        }
        let item = |item: avcode_events::NativeSubagentItem| -> ThreadEvent {
            if native {
                ThreadEvent::NativeSubagentEntry {
                    id: "native".into(),
                    item,
                    owning_turn_start: Some(Seq(1)),
                }
            } else {
                item.into()
            }
        };
        let mut call = ToolCall::new(ToolCallId::new("write"), "Write a.rs", ToolKind::Edit);
        call.raw_input = Some(r#"{"file_path":"a.rs","content":"first"}"#.into());
        let mut decision = request(3);
        if let ThreadEvent::PermissionRequest { subagent, .. } = &mut decision.event {
            *subagent = native.then(|| "native".into());
        }
        tab.apply_live(
            &entry(1, ThreadEvent::UserMessage { text: "Go".into() }),
            |_| {},
        );
        tab.apply_live(
            &entry(2, item(avcode_events::NativeSubagentItem::ToolCall(call))),
            |_| {},
        );
        tab.apply_live(&decision, |_| {});
        assert_eq!(blocked(&tab), None);
        let update = avcode_events::ToolCallUpdate::new(ToolCallId::new("write"))
            .content(vec![avcode_events::ToolCallContent::Unknown]);
        tab.apply_live(
            &entry(
                5,
                item(avcode_events::NativeSubagentItem::ToolCallUpdate(update)),
            ),
            |_| {},
        );
        tab.prepare_page(RequestId(2), PageKind::CatchUp);
        assert_eq!(
            blocked(&tab),
            Some(Blocked::CallLoading),
            "native={native}, delegated={delegated}"
        );
    }
}

#[test]
fn only_gaps_that_can_affect_the_waiting_call_block_it() {
    for gap in [1, 3, 6] {
        let mut tab = tab();
        let mut call = ToolCall::new(ToolCallId::new("write"), "Write a.rs", ToolKind::Edit);
        call.raw_input = Some(r#"{"file_path":"a.rs","content":"complete"}"#.into());
        let mut source = page(
            vec![
                entry(2, ThreadEvent::UserMessage { text: "Go".into() }),
                entry(4, ThreadEvent::ToolCall(call)),
                request(5),
            ],
            None,
        );
        // Fill both sequence slots around the call. Exactly one is a gap.
        for seq in [1, 3, 6] {
            if seq == gap {
                source.gaps.push(avcode_events::ReplayGap {
                    first: Seq(seq),
                    last: Seq(seq),
                });
            } else {
                source
                    .entries
                    .push(entry(seq, ThreadEvent::TurnProgress { stalled: false }));
            }
        }
        source.entries.sort_by_key(|entry| entry.seq);
        source.turn_open_after = Some(Seq(2));
        tab.prepare_page(RequestId(1), PageKind::Newest);
        tab.receive_page(Some(RequestId(1)), source, |_| {});
        let review = tab.permission_review(&PermissionId::new("write")).unwrap();
        let now = std::time::Instant::now();
        let drawn = review.present(
            None,
            crate::permission::allow_rule::Presentation::new(true, true),
            now,
        );
        assert_eq!(
            review.blocked(drawn, now + crate::permission::allow_rule::SETTLING_TIME),
            (gap >= 2).then_some(Blocked::CallUnknown),
            "gap={gap}"
        );
    }
}

#[test]
fn a_found_call_waits_for_older_pages_from_its_turn() {
    let mut tab = tab();
    let mut call = ToolCall::new(ToolCallId::new("write"), "Write a.rs", ToolKind::Edit);
    call.raw_input = Some(r#"{"file_path":"a.rs","content":"preview"}"#.into());
    tab.prepare_page(RequestId(1), PageKind::Newest);
    tab.receive_page(
        Some(RequestId(1)),
        page(
            vec![entry(3, ThreadEvent::ToolCall(call)), request(4)],
            Some(3),
        ),
        |_| {},
    );
    assert_eq!(blocked(&tab), Some(Blocked::CallLoading));

    let mut early_update = avcode_events::ToolCallUpdate::new(ToolCallId::new("write"));
    early_update.payload.raw_input_bytes = Some(70_000);
    tab.prepare_page(RequestId(2), PageKind::Older);
    tab.receive_page(
        Some(RequestId(2)),
        page(
            vec![
                entry(1, ThreadEvent::UserMessage { text: "Go".into() }),
                entry(2, ThreadEvent::ToolCallUpdate(early_update)),
            ],
            None,
        ),
        |_| {},
    );
    assert_eq!(blocked(&tab), Some(Blocked::InputUnavailable));
}
