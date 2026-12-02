//! Wave 2 recheck, part A: probes of the engine's permission evidence.

use super::*;
use avcode_events::{
    NativeTimelineGapReason, PermissionMode, PermissionOption, PermissionOptionId, StopReason,
    ToolCall, ToolCallUpdate, ToolKind,
};

fn entry(seq: u64, event: ThreadEvent) -> ThreadLogEntry {
    ThreadLogEntry {
        seq: Seq(seq),
        time_ms: 0,
        event,
    }
}

fn call(id: &str) -> ThreadEvent {
    ThreadEvent::ToolCall(ToolCall::new(
        ToolCallId::new(id),
        "Prepared call",
        ToolKind::Execute,
    ))
}

fn input(id: &str, text: &str) -> ToolCallUpdate {
    let mut update = ToolCallUpdate::new(ToolCallId::new(id));
    update.raw_input = Some(text.into());
    update
}

fn request(id: &str, tool: &str, subagent: Option<&str>, grant: Option<&str>) -> ThreadEvent {
    ThreadEvent::PermissionRequest {
        id: PermissionId::new(id),
        tool_call: ToolCallId::new(tool),
        options: vec![PermissionOption {
            id: PermissionOptionId::new("allow"),
            label: "Allow".into(),
            kind: PermissionOptionKind::AllowOnce,
        }],
        grant: grant.map(str::to_owned),
        subagent: subagent.map(str::to_owned),
        target: None,
    }
}

fn user() -> ThreadEvent {
    ThreadEvent::UserMessage {
        text: "Work".into(),
    }
}

fn end() -> ThreadEvent {
    ThreadEvent::TurnEnd {
        reason: StopReason::Completed,
        failure: None,
        detail: None,
        stop_origin: None,
    }
}

fn native(owner: &str, item: NativeSubagentItem) -> ThreadEvent {
    ThreadEvent::NativeSubagentEntry {
        id: owner.into(),
        item,
        owning_turn_start: None,
    }
}

#[test]
fn probe_equal_call_id_in_another_scope_does_not_change_the_root_review() {
    let id = PermissionId::new("p");
    let mut reviews = Reviews::default();
    reviews.observe_entries(&[
        entry(1, user()),
        entry(2, call("tool")),
        entry(3, ThreadEvent::ToolCallUpdate(input("tool", "root input"))),
        entry(4, request("p", "tool", None, None)),
    ]);
    let (before, version, _) = reviews.evidence(&id, Seq(4)).unwrap();
    reviews.issued(&id, version);
    reviews.observe(&entry(
        5,
        native(
            "agent",
            NativeSubagentItem::ToolCall(ToolCall::new(
                ToolCallId::new("tool"),
                "Native call",
                ToolKind::Execute,
            )),
        ),
    ));
    reviews.observe(&entry(
        6,
        native(
            "agent",
            NativeSubagentItem::ToolCallUpdate(input("tool", "native input")),
        ),
    ));
    let (after, again, _) = reviews.evidence(&id, Seq(4)).unwrap();
    assert_eq!(before, after);
    assert_eq!(version, again);
    assert!(reviews.current(&id, version, false));
}

#[test]
fn probe_equal_call_id_at_the_root_does_not_change_a_native_review() {
    let id = PermissionId::new("p");
    let mut reviews = Reviews::default();
    reviews.observe_entries(&[
        entry(1, user()),
        entry(
            2,
            native(
                "agent",
                NativeSubagentItem::ToolCall(ToolCall::new(
                    ToolCallId::new("tool"),
                    "Native call",
                    ToolKind::Execute,
                )),
            ),
        ),
        entry(3, request("p", "tool", Some("agent"), None)),
    ]);
    let (before, version, _) = reviews.evidence(&id, Seq(3)).unwrap();
    assert!(version.is_some());
    reviews.issued(&id, version);
    reviews.observe(&entry(4, call("tool")));
    reviews.observe(&entry(
        5,
        ThreadEvent::ToolCallUpdate(input("tool", "root")),
    ));
    let (after, again, _) = reviews.evidence(&id, Seq(3)).unwrap();
    assert_eq!(before, after);
    assert_eq!(version, again);
    assert!(reviews.current(&id, version, false));
}

#[test]
fn probe_each_field_keeps_its_latest_supplier_and_older_inputs_drop_out() {
    let id = PermissionId::new("p");
    let mut title = ToolCallUpdate::new(ToolCallId::new("tool"));
    title.title = Some("Renamed".into());
    let mut reviews = Reviews::default();
    reviews.observe_entries(&[
        entry(1, user()),
        entry(2, call("tool")),
        entry(3, ThreadEvent::ToolCallUpdate(input("tool", "first"))),
        entry(4, ThreadEvent::ToolCallUpdate(title)),
        entry(5, ThreadEvent::ToolCallUpdate(input("tool", "second"))),
        entry(6, request("p", "tool", None, None)),
    ]);
    let (addresses, version, _) = reviews.evidence(&id, Seq(6)).unwrap();
    assert_eq!(addresses, [Seq(2), Seq(4), Seq(5), Seq(6)]);
    assert_eq!(version, Some(Seq(6)));
}

/// A reused call id starts with an empty set of early fields.
#[test]
fn probe_a_turn_cannot_supply_early_input_to_the_next_turn() {
    let id = PermissionId::new("p");
    let mut reviews = Reviews::default();
    reviews.observe_entries(&[
        entry(1, user()),
        entry(
            2,
            ThreadEvent::ToolCallUpdate(input("tool", "rm -rf build")),
        ),
        entry(3, end()),
        entry(4, user()),
        entry(5, call("tool")),
        entry(6, request("p", "tool", None, None)),
    ]);
    let (addresses, version, _) = reviews.evidence(&id, Seq(6)).unwrap();
    assert_eq!(addresses, [Seq(5), Seq(6)]);
    assert!(version.is_some());
}

#[test]
fn probe_gaps_and_unknown_native_entries() {
    let id = PermissionId::new("p");
    let base = || {
        let mut reviews = Reviews::default();
        reviews.observe_entries(&[
            entry(1, ThreadEvent::LogEntryUnreadable),
            entry(2, user()),
            entry(
                3,
                native(
                    "agent",
                    NativeSubagentItem::ToolCall(ToolCall::new(
                        ToolCallId::new("tool"),
                        "Native call",
                        ToolKind::Execute,
                    )),
                ),
            ),
            entry(4, request("p", "tool", Some("agent"), None)),
        ]);
        reviews
    };
    // An unrelated old gap before the turn does not block.
    let reviews = base();
    assert!(reviews.evidence(&id, Seq(4)).unwrap().1.is_some());
    // A gap in another native owner does not block.
    let mut reviews = base();
    reviews.observe(&entry(
        5,
        ThreadEvent::NativeTimelineGap {
            id: "other".into(),
            reason: NativeTimelineGapReason::OutputLimit,
        },
    ));
    reviews.observe(&entry(6, native("other", NativeSubagentItem::Unknown)));
    assert!(reviews.evidence(&id, Seq(4)).unwrap().1.is_some());
    // A gap for its own owner blocks.
    let mut reviews = base();
    reviews.observe(&entry(
        5,
        ThreadEvent::NativeTimelineGap {
            id: "agent".into(),
            reason: NativeTimelineGapReason::OutputLimit,
        },
    ));
    assert!(reviews.evidence(&id, Seq(4)).unwrap().1.is_none());
    // An unknown native entry for its own owner blocks.
    let mut reviews = base();
    reviews.observe(&entry(5, native("agent", NativeSubagentItem::Unknown)));
    assert!(reviews.evidence(&id, Seq(4)).unwrap().1.is_none());
    // An unknown entry of unknown scope blocks.
    let mut reviews = base();
    reviews.observe(&entry(5, ThreadEvent::Unknown));
    assert!(reviews.evidence(&id, Seq(4)).unwrap().1.is_none());
    // A relevant gap after the turn's opening blocks.
    let mut reviews = base();
    reviews.observe(&entry(
        5,
        ThreadEvent::LogEntryTooLarge { original_bytes: 1 },
    ));
    assert!(reviews.evidence(&id, Seq(4)).unwrap().1.is_none());
}

#[test]
fn probe_a_grant_candidate_or_mode_change_after_presentation_needs_a_new_review() {
    let id = PermissionId::new("p");
    let mut reviews = Reviews::default();
    reviews.observe_entries(&[
        entry(1, user()),
        entry(2, call("tool")),
        entry(3, request("p", "tool", None, Some("Bash(ls)"))),
    ]);
    let (_, version, others) = reviews.evidence(&id, Seq(3)).unwrap();
    assert_eq!(others, 0);
    reviews.issued(&id, version);
    assert!(reviews.current(&id, version, true));
    reviews.observe(&entry(4, call("second")));
    reviews.observe(&entry(5, request("q", "second", None, Some("Bash(ls)"))));
    assert!(!reviews.current(&id, version, true));
    assert!(!reviews.current(&id, version, false));
    let (_, version, others) = reviews.evidence(&id, Seq(3)).unwrap();
    assert_eq!(others, 1);
    reviews.issued(&id, version);
    assert!(reviews.current(&id, version, true));
    reviews.observe(&entry(
        6,
        ThreadEvent::PermissionModeChanged {
            requested: PermissionMode::Ask,
            effective: PermissionMode::Ask,
            cause: avcode_events::PermissionModeCause::Person,
        },
    ));
    assert!(!reviews.current(&id, version, false));
}

/// An Allow needs the version from a completed read.
#[test]
fn probe_allow_requires_an_issued_version() {
    let id = PermissionId::new("p");
    let mut reviews = Reviews::default();
    reviews.observe_entries(&[
        entry(1, user()),
        entry(2, call("tool")),
        entry(3, request("p", "tool", None, None)),
    ]);
    assert!(!reviews.current(&id, None, false));
    // Guessing the latest entry's sequence still cannot answer the request.
    reviews.observe(&entry(4, ThreadEvent::ToolCallUpdate(input("tool", "x"))));
    assert!(!reviews.current(&id, None, false));
    assert!(!reviews.current(&id, Some(Seq(4)), false));
}

/// A stopped scan leaves the review unknown and lets a later read try again.
#[test]
fn probe_a_scan_that_gives_up_can_be_retried() {
    let id = PermissionId::new("p");
    let mut reviews = Reviews::default();
    let mut entries = vec![entry(1, user()), entry(2, call("tool"))];
    for seq in 3..=600 {
        entries.push(entry(seq, call(&format!("side-{seq}"))));
    }
    entries.push(entry(601, request("p", "tool", None, None)));
    reviews.observe_entries(&entries);
    assert_eq!(reviews.evidence(&id, Seq(601)).unwrap().1, None);
    let scan = reviews.begin_scan(&id, Seq(601));
    assert!(scan.is_some());
    drop(scan);
    assert_eq!(reviews.evidence(&id, Seq(601)).unwrap().1, None);
    let mut retry = reviews.begin_scan(&id, Seq(601)).unwrap();
    for entry in &entries {
        retry.observe(entry);
    }
    reviews.finish_scan(&retry);
    assert_eq!(reviews.evidence(&id, Seq(601)).unwrap().1, Some(Seq(601)));
}

/// A fresh turn has no dependencies on a prior turnover.
#[test]
fn probe_a_fresh_turn_after_a_turnover_needs_no_scan() {
    let id = PermissionId::new("late");
    let mut reviews = Reviews::default();
    reviews.observe(&entry(1, user()));
    for seq in 2..=600 {
        reviews.observe(&entry(seq, call(&format!("side-{seq}"))));
    }
    reviews.observe(&entry(601, end()));
    reviews.observe(&entry(602, user()));
    reviews.observe(&entry(603, call("fresh")));
    reviews.observe(&entry(604, request("late", "fresh", None, None)));
    let (addresses, version, _) = reviews.evidence(&id, Seq(604)).unwrap();
    assert_eq!(addresses, [Seq(603), Seq(604)]);
    assert_eq!(version, Some(Seq(604)));
    assert!(reviews.begin_scan(&id, Seq(604)).is_none());
}

fn subagent(status: SubagentStatus, title: Option<&str>) -> ThreadEvent {
    ThreadEvent::Subagent {
        id: "agent".into(),
        parent: None,
        tool_call: None,
        status,
        title: title.map(str::to_owned),
    }
}

#[test]
fn a_new_opening_drops_announced_fields_delegations_and_old_versions() {
    use avcode_events::{DelegationLink, DelegationRequest, DelegationState, ThreadId, TurnId};

    let id = PermissionId::new("p");
    let mut reviews = Reviews::default();
    reviews.observe_entries(&[
        entry(1, user()),
        entry(2, call("tool")),
        entry(3, ThreadEvent::ToolCallUpdate(input("tool", "earlier"))),
        entry(
            4,
            ThreadEvent::DelegationRequested(DelegationRequest {
                id: DelegationId("old".into()),
                tool_call: ToolCallId::new("tool"),
                turn: TurnId(Seq(1)),
                ..Default::default()
            }),
        ),
        entry(5, request("p", "tool", None, Some("matching grant"))),
        entry(
            6,
            request("other", "another tool", None, Some("matching grant")),
        ),
        entry(
            7,
            ThreadEvent::DelegatedThreadLinked(DelegationLink {
                delegation: DelegationId("old".into()),
                child: ThreadId::new("child"),
                turn: TurnId(Seq(1)),
                effective_mode: PermissionMode::Ask,
            }),
        ),
        entry(
            8,
            ThreadEvent::DelegationChanged {
                delegation: DelegationId("old".into()),
                state: DelegationState::Running,
            },
        ),
    ]);
    let (addresses, old_version, other_waiting) = reviews.evidence(&id, Seq(5)).unwrap();
    assert_eq!(addresses, [Seq(2), Seq(3), Seq(4), Seq(5), Seq(7), Seq(8)]);
    assert_eq!(other_waiting, 1);
    reviews.issued(&id, old_version);
    reviews.observe_entries(&[
        entry(9, end()),
        entry(10, user()),
        entry(
            11,
            ThreadEvent::DelegationRequested(DelegationRequest {
                id: DelegationId("late".into()),
                tool_call: ToolCallId::new("tool"),
                turn: TurnId(Seq(1)),
                ..Default::default()
            }),
        ),
        entry(12, call("tool")),
        entry(13, request("p", "tool", None, Some("matching grant"))),
    ]);
    assert_eq!(
        reviews.evidence(&id, Seq(13)).unwrap(),
        (vec![Seq(12), Seq(13)], Some(Seq(13)), 0)
    );
    assert!(!reviews.current(&id, old_version, false));
}

#[test]
fn a_new_turn_does_not_inherit_sparse_fields_plan_chunks_or_status() {
    use avcode_events::{Location, ToolCallContent, ToolStatus};

    let id = PermissionId::new("p");
    let tool = ToolCallId::new("tool");
    let mut fields = input(&tool.0, "previous input");
    fields.title = Some("previous title".into());
    fields.kind = Some(ToolKind::Edit);
    fields.locations = Some(vec![Location {
        path: "previous/path".into(),
        line: None,
    }]);
    fields.content = Some(vec![ToolCallContent::Text {
        text: "previous content".into(),
    }]);
    let mut status = ToolCallUpdate::new(tool.clone());
    status.status = Some(ToolStatus::Completed);
    let mut reviews = Reviews::default();
    reviews.observe_entries(&[
        entry(1, user()),
        entry(2, call(&tool.0)),
        entry(3, ThreadEvent::ToolCallUpdate(fields)),
        entry(
            4,
            ThreadEvent::ProposedPlanChunk {
                id: tool.clone(),
                text: "old plan".into(),
            },
        ),
        entry(5, ThreadEvent::ToolCallUpdate(status)),
        entry(6, request("p", &tool.0, None, None)),
    ]);
    assert_eq!(
        reviews.evidence(&id, Seq(6)).unwrap().0,
        [Seq(2), Seq(3), Seq(4), Seq(5), Seq(6)]
    );
    reviews.observe_entries(&[
        entry(7, end()),
        entry(8, user()),
        entry(9, call(&tool.0)),
        entry(10, request("p", &tool.0, None, None)),
    ]);
    assert_eq!(reviews.evidence(&id, Seq(10)).unwrap().0, [Seq(9), Seq(10)]);
}

#[test]
fn a_native_scope_cannot_reuse_fields_titles_or_gaps_from_its_previous_owner() {
    let old = PermissionId::new("old");
    let fresh = PermissionId::new("p");
    let mut reviews = Reviews::default();
    let tool = || {
        NativeSubagentItem::ToolCall(ToolCall::new(
            ToolCallId::new("tool"),
            "Call",
            ToolKind::Execute,
        ))
    };
    reviews.observe_entries(&[
        entry(1, user()),
        entry(2, subagent(SubagentStatus::Started, Some("old title"))),
        entry(3, native("agent", tool())),
        entry(
            4,
            native(
                "agent",
                NativeSubagentItem::ToolCallUpdate(input("tool", "earlier")),
            ),
        ),
        entry(5, request("old", "tool", Some("agent"), None)),
    ]);
    let (_, version, _) = reviews.evidence(&old, Seq(5)).unwrap();
    reviews.issued(&old, version);
    reviews.observe_entries(&[
        entry(6, native("agent", NativeSubagentItem::Unknown)),
        entry(7, subagent(SubagentStatus::Completed, None)),
        entry(
            8,
            native(
                "agent",
                NativeSubagentItem::ToolCallUpdate(input("tool", "late")),
            ),
        ),
        entry(9, subagent(SubagentStatus::Started, None)),
        entry(10, native("agent", tool())),
        entry(11, request("p", "tool", Some("agent"), None)),
    ]);
    assert_eq!(
        reviews.evidence(&old, Seq(5)).unwrap(),
        (vec![Seq(5)], None, 0)
    );
    assert!(!reviews.current(&old, version, false));
    assert_eq!(
        reviews.evidence(&fresh, Seq(11)).unwrap(),
        (vec![Seq(10), Seq(11)], Some(Seq(11)), 0)
    );
    reviews.observe_entries(&[
        entry(12, end()),
        entry(13, user()),
        entry(
            14,
            ThreadEvent::NativeSubagentEntry {
                id: "agent".into(),
                item: NativeSubagentItem::ToolCallUpdate(input("tool", "from the old root")),
                owning_turn_start: Some(Seq(1)),
            },
        ),
        entry(15, native("agent", tool())),
        entry(16, request("p", "tool", Some("agent"), None)),
    ]);
    assert_eq!(
        reviews.evidence(&fresh, Seq(16)).unwrap(),
        (vec![Seq(15), Seq(16)], Some(Seq(16)), 0)
    );
}

#[test]
fn a_session_reset_retains_thread_policy_and_retires_old_review_sources() {
    let old = PermissionId::new("old");
    let fresh = PermissionId::new("p");
    let mut reviews = Reviews::default();
    reviews.observe_entries(&[
        entry(1, user()),
        entry(
            2,
            ThreadEvent::PermissionModeChanged {
                requested: PermissionMode::Ask,
                effective: PermissionMode::Ask,
                cause: avcode_events::PermissionModeCause::Person,
            },
        ),
        entry(3, call("tool")),
        entry(4, ThreadEvent::ToolCallUpdate(input("tool", "earlier"))),
        entry(5, request("old", "tool", None, None)),
    ]);
    let (_, version, _) = reviews.evidence(&old, Seq(5)).unwrap();
    reviews.issued(&old, version);
    reviews.observe_entries(&[
        entry(
            6,
            subagent(SubagentStatus::Started, Some("old native title")),
        ),
        entry(7, native("agent", NativeSubagentItem::Unknown)),
        entry(8, ThreadEvent::Unknown),
    ]);
    reviews.observe(&entry(9, ThreadEvent::HarnessSessionReset));
    assert_eq!(
        reviews.opening,
        Some(Seq(1)),
        "the root turn is still running"
    );
    assert_eq!(reviews.scope_start, Some(Seq(10)));
    assert!(reviews.recent.is_empty());
    assert!(reviews.delegations.is_empty());
    assert!(reviews.native_titles.is_empty());
    assert!(reviews.native_gaps.is_empty());
    assert!(reviews.native_scopes.is_empty());
    assert_eq!(reviews.ambiguity, None);
    reviews.observe_entries(&[
        entry(10, call("tool")),
        entry(11, request("p", "tool", None, None)),
    ]);
    assert_eq!(reviews.mode, Some(Seq(2)));
    assert_eq!(reviews.revision(&old, Seq(5)), Some(Seq(9)));
    assert_eq!(
        reviews.evidence(&old, Seq(5)).unwrap(),
        (vec![Seq(5)], None, 0)
    );
    assert_eq!(
        reviews.evidence(&fresh, Seq(11)).unwrap(),
        (vec![Seq(10), Seq(11)], Some(Seq(11)), 0)
    );
    assert!(!reviews.current(&old, version, false));
}
