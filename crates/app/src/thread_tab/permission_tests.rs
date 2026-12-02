//! The app accepts evidence only for the waiting request and its current receipt.

use std::time::Instant;

use avcode_events::{
    DriverSpec, PendingPermissionSummary, PermissionId, RequestId, Seq, ThreadEvent, ThreadId,
    ThreadInfo, ThreadLogEntry, ThreadSummary, ToolCall, ToolCallId, ToolCallUpdate, ToolKind,
};

use super::ThreadTab;
use crate::permission::allow_rule::{Blocked, Presentation, SETTLING_TIME, Shown};

fn entry(seq: u64, event: ThreadEvent) -> ThreadLogEntry {
    ThreadLogEntry {
        seq: Seq(seq),
        time_ms: seq,
        event,
    }
}

fn tab() -> (ThreadTab, PermissionId, ToolCallId) {
    let info = ThreadInfo {
        id: ThreadId::new("waiting"),
        parent: None,
        driver: DriverSpec::Scripted {
            script: "permission".into(),
        },
    };
    let id = PermissionId::new("p400");
    let tool = ToolCallId::new("read");
    let mut summary = ThreadSummary::new(info.clone(), "Waiting".into(), 0);
    summary.pending_permissions.push(PendingPermissionSummary {
        id: id.clone(),
        tool_call: tool.clone(),
        seq: Seq(400),
        title: "List the folder".into(),
        options: Vec::new(),
        subagent: None,
    });
    let mut tab = ThreadTab::new(info, false);
    tab.update_waiting(&summary);
    (tab, id, tool)
}

fn evidence(id: &PermissionId, tool: &ToolCallId) -> Vec<ThreadLogEntry> {
    let mut call = ToolCall::new(tool.clone(), "List the folder", ToolKind::Execute);
    call.raw_input = Some(r#"{"command":"ls"}"#.into());
    vec![
        entry(3, ThreadEvent::ToolCall(call)),
        entry(
            400,
            ThreadEvent::PermissionRequest {
                id: id.clone(),
                tool_call: tool.clone(),
                options: Vec::new(),
                grant: None,
                subagent: None,
                target: Some(avcode_events::PermissionTarget::Review {
                    description: avcode_events::PermissionDescription::Described {
                        tool: "Scripted tool".into(),
                    },
                    scope: None,
                    target: None,
                }),
            },
        ),
    ]
}

#[test]
fn permission_remains_in_the_deck_while_evidence_is_missing() {
    let (mut tab, id, _) = tab();
    assert_eq!(tab.decisions.order().len(), 1);
    assert_eq!(tab.permission_read_needed(&id), Some(Seq(400)));
    assert_eq!(
        tab.permission_review(&id).unwrap().blocked_as(Shown::Whole),
        Some(Blocked::CallLoading)
    );
    tab.begin_permission_read(&id, RequestId(1));
    assert!(tab.reject_permission_read(RequestId(1)));
    assert_eq!(
        tab.permission_review(&id).unwrap().blocked_as(Shown::Whole),
        Some(Blocked::CallUnknown)
    );
    assert_eq!(tab.decisions.order().len(), 1);
}

#[test]
fn a_new_input_invalidates_the_old_receipt_and_requires_a_new_presentation() {
    let (mut tab, id, tool) = tab();
    let mut entries = evidence(&id, &tool);
    let now = Instant::now();
    tab.begin_permission_read(&id, RequestId(1));
    assert!(tab.accept_permission_read(
        (&id, Seq(400), RequestId(1), Seq::FIRST),
        Some(Seq(400)),
        0,
        &entries
    ));
    let review = tab.permission_review(&id).unwrap();
    let shown = review.present(None, Presentation::new(true, true), now);
    assert_eq!(review.blocked(shown, now + SETTLING_TIME), None);

    let mut update = ToolCallUpdate::new(tool);
    update.raw_input = Some(r#"{"command":"pwd"}"#.into());
    entries.push(entry(5000, ThreadEvent::ToolCallUpdate(update)));
    assert!(tab.observe_permission_changes(&entries[2..]));
    tab.begin_permission_read(&id, RequestId(2));
    assert!(!tab.accept_permission_read(
        (&id, Seq(400), RequestId(1), Seq::FIRST),
        Some(Seq(400)),
        0,
        &entries
    ));
    assert!(!tab.accept_permission_read(
        (&id, Seq(401), RequestId(2), Seq::FIRST),
        Some(Seq(5000)),
        0,
        &entries
    ));
    assert!(tab.accept_permission_read(
        (&id, Seq(400), RequestId(2), Seq::FIRST),
        Some(Seq(5000)),
        0,
        &entries
    ));

    let review = tab.permission_review(&id).unwrap();
    assert_eq!(review.details.target, "pwd");
    assert_eq!(
        review.blocked(shown, now + SETTLING_TIME),
        Some(Blocked::Changed)
    );
    let shown = review.present(shown, Presentation::new(true, true), now);
    assert_eq!(review.blocked(shown, now + SETTLING_TIME), None);
}

#[test]
fn evidence_without_an_engine_version_never_allows() {
    let (mut tab, id, tool) = tab();
    tab.begin_permission_read(&id, RequestId(1));
    assert!(tab.accept_permission_read(
        (&id, Seq(400), RequestId(1), Seq::FIRST),
        None,
        0,
        &evidence(&id, &tool)
    ));
    assert_eq!(
        tab.permission_review(&id).unwrap().blocked_as(Shown::Whole),
        Some(Blocked::CallUnknown)
    );
    assert_eq!(tab.permission_evidence_version(&id), None);
}

#[test]
fn missing_saved_input_cannot_allow_even_when_the_review_reached_the_end() {
    let (mut tab, id, tool) = tab();
    let mut entries = evidence(&id, &tool);
    let ThreadEvent::ToolCall(call) = &mut entries[0].event else {
        panic!("expected a tool call");
    };
    call.raw_input = None;
    call.payload.raw_input_at = Some(Seq(3));
    call.payload.raw_input_bytes = Some(70_000);
    tab.begin_permission_read(&id, RequestId(1));
    assert!(tab.accept_permission_read(
        (&id, Seq(400), RequestId(1), Seq::FIRST),
        None,
        0,
        &entries
    ));
    assert!(
        tab.permission_review(&id)
            .unwrap()
            .blocked_as(Shown::Whole)
            .is_some()
    );
    assert_eq!(tab.permission_evidence_version(&id), None);
}
