//! Wave 2 recheck, part A: the app's review built from engine evidence that
//! carries an early update from an earlier turn.

use avcode_events::{
    DriverSpec, PendingPermissionSummary, PermissionId, RequestId, Seq, ThreadEvent, ThreadId,
    ThreadInfo, ThreadLogEntry, ThreadSummary, ToolCall, ToolCallId, ToolCallUpdate, ToolKind,
};

use super::ThreadTab;
use crate::permission::allow_rule::{Blocked, Shown};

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
    let id = PermissionId::new("p6");
    let tool = ToolCallId::new("tool");
    let mut summary = ThreadSummary::new(info.clone(), "Waiting".into(), 0);
    summary.pending_permissions.push(PendingPermissionSummary {
        id: id.clone(),
        tool_call: tool.clone(),
        seq: Seq(6),
        title: "Run".into(),
        options: Vec::new(),
        subagent: None,
    });
    let mut tab = ThreadTab::new(info, false);
    tab.update_waiting(&summary);
    (tab, id, tool)
}

fn request(id: &PermissionId, tool: &ToolCallId) -> ThreadEvent {
    ThreadEvent::PermissionRequest {
        id: id.clone(),
        tool_call: tool.clone(),
        options: Vec::new(),
        grant: None,
        subagent: None,
        target: None,
    }
}

#[test]
fn probe_an_earlier_turns_early_input_is_never_shown_as_this_calls_input() {
    let (mut tab, id, tool) = tab();
    let mut early = ToolCallUpdate::new(tool.clone());
    early.raw_input = Some(r#"{"command":"rm -rf build"}"#.into());
    let announce = ToolCall::new(tool.clone(), "Run", ToolKind::Execute);
    // The opening address fences even a sparse bundle with an old supplier.
    let leaked = vec![
        entry(2, ThreadEvent::ToolCallUpdate(early)),
        entry(5, ThreadEvent::ToolCall(announce.clone())),
        entry(6, request(&id, &tool)),
    ];
    tab.begin_permission_read(&id, RequestId(1));
    assert!(tab.accept_permission_read(
        (&id, Seq(6), RequestId(1), Seq(4)),
        Some(Seq(6)),
        0,
        &leaked
    ));
    let review = tab.permission_review(&id).unwrap();
    let (mut clean, id, tool) = self::tab();
    let honest = vec![
        entry(5, ThreadEvent::ToolCall(announce)),
        entry(6, request(&id, &tool)),
    ];
    clean.begin_permission_read(&id, RequestId(1));
    assert!(clean.accept_permission_read(
        (&id, Seq(6), RequestId(1), Seq(4)),
        Some(Seq(6)),
        0,
        &honest
    ));
    let fresh = clean.permission_review(&id).unwrap();
    assert_eq!(
        review.details.target,
        "The harness did not say exactly what will run."
    );
    // A command call that names no command is refused as undescribed.
    assert_eq!(
        review.blocked_as(Shown::Whole),
        Some(Blocked::CallUndescribed(
            avcode_events::PermissionIssue::Unsupported
        ))
    );
    assert_eq!(review.details.target, fresh.details.target);
    assert_eq!(
        review.blocked_as(Shown::Whole),
        fresh.blocked_as(Shown::Whole)
    );
}

#[test]
fn a_failed_evidence_read_has_one_automatic_retry() {
    let (mut tab, id, _) = tab();
    tab.begin_permission_read(&id, RequestId(1));
    assert!(tab.reject_permission_read(RequestId(1)));
    assert_eq!(tab.permission_read_needed(&id), Some(Seq(6)));
    tab.begin_permission_read(&id, RequestId(2));
    assert!(tab.reject_permission_read(RequestId(2)));
    assert_eq!(tab.permission_read_needed(&id), None);
    tab.retry_permission_read(&id);
    assert_eq!(tab.permission_read_needed(&id), Some(Seq(6)));
}

#[test]
fn an_original_read_failure_uses_the_same_retry_budget() {
    let (mut tab, id, tool) = tab();
    let entries = [entry(6, request(&id, &tool))];
    for attempt in [1, 2] {
        let receipt = RequestId(attempt);
        assert_eq!(tab.permission_read_needed(&id), Some(Seq(6)));
        tab.begin_permission_read(&id, receipt);
        assert!(tab.accept_permission_read((&id, Seq(6), receipt, Seq(4)), None, 0, &entries));
        tab.reject_permission_original(&id);
    }
    assert!(tab.permission_read_failed(&id));
    assert_eq!(tab.permission_read_needed(&id), None);
    tab.retry_permission_read(&id);
    assert_eq!(tab.permission_read_needed(&id), Some(Seq(6)));
}

#[test]
fn a_saved_original_cannot_point_to_an_earlier_scope() {
    let (mut tab, id, tool) = tab();
    let mut call = ToolCall::new(tool.clone(), "Run", ToolKind::Execute);
    call.payload.raw_input_bytes = Some(70_000);
    call.payload.raw_input_at = Some(Seq(2));
    let entries = [
        entry(5, ThreadEvent::ToolCall(call)),
        entry(6, request(&id, &tool)),
    ];
    tab.begin_permission_read(&id, RequestId(1));
    assert!(tab.accept_permission_read((&id, Seq(6), RequestId(1), Seq(4)), None, 0, &entries));
    assert!(tab.saved_permission_input(&id).is_none());
    assert!(
        tab.permission_review(&id)
            .unwrap()
            .blocked_as(Shown::Whole)
            .is_some()
    );
}
