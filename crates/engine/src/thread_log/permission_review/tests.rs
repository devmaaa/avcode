use super::*;
use avcode_events::{Location, ToolCall, ToolCallUpdate, ToolKind};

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

fn request() -> ThreadEvent {
    ThreadEvent::PermissionRequest {
        id: PermissionId::new("permission"),
        tool_call: ToolCallId::new("tool"),
        options: Vec::new(),
        grant: None,
        subagent: None,
        target: None,
    }
}

#[test]
fn waiting_permissions_keep_sparse_sources_even_when_the_tool_cache_turns_over() {
    let id = PermissionId::new("permission");
    let tool = ToolCallId::new("tool");
    let mut early = ToolCallUpdate::new(tool.clone());
    early.locations = Some(vec![Location {
        path: "first".into(),
        line: None,
    }]);
    let mut previous_input = ToolCallUpdate::new(tool.clone());
    previous_input.raw_input = Some("old".into());
    let mut latest_input = ToolCallUpdate::new(tool);
    latest_input.raw_input = Some("current".into());
    let mut reviews = Reviews::default();
    reviews.observe_entries(&[
        entry(
            1,
            ThreadEvent::UserMessage {
                text: "Work".into(),
            },
        ),
        entry(2, ThreadEvent::ToolCallUpdate(early)),
        entry(3, call("tool")),
        entry(4, ThreadEvent::ToolCallUpdate(previous_input)),
        entry(5, request()),
    ]);
    for seq in 6..=50_005 {
        reviews.observe(&entry(seq, call(&format!("side-{seq}"))));
    }
    let (sources, version, _) = reviews.evidence(&id, Seq(5)).unwrap();
    assert_eq!(sources, [Seq(2), Seq(3), Seq(4), Seq(5)]);
    assert_eq!(version, Some(Seq(5)));
    reviews.issued(&id, version);
    assert!(reviews.current(&id, version, false));
    reviews.observe(&entry(50_006, ThreadEvent::ToolCallUpdate(latest_input)));
    assert!(!reviews.current(&id, version, false));
    let (sources, version, _) = reviews.evidence(&id, Seq(5)).unwrap();
    assert_eq!(sources, [Seq(2), Seq(3), Seq(5), Seq(50_006)]);
    assert!(!reviews.current(&id, version, false));
    reviews.issued(&id, version);
    assert!(!reviews.current(&id, None, false));
    assert!(reviews.current(&id, version, false));
    assert!(reviews.evidence(&id, Seq(6)).is_none());
}

#[test]
fn fallback_can_find_an_evicted_announcement_and_a_gap_blocks_its_review() {
    let id = PermissionId::new("permission");
    let mut reviews = Reviews::default();
    let entries: Vec<_> = (1..=515)
        .map(|seq| {
            entry(
                seq,
                match seq {
                    1 => ThreadEvent::UserMessage {
                        text: "Work".into(),
                    },
                    2 => call("tool"),
                    515 => request(),
                    _ => call(&format!("other-{seq}")),
                },
            )
        })
        .collect();
    reviews.observe_entries(&entries);
    let (_, version, _) = reviews.evidence(&id, Seq(515)).unwrap();
    assert_eq!(version, None);
    let mut scan = reviews.begin_scan(&id, Seq(515)).unwrap();
    for entry in &entries {
        scan.observe(entry);
    }
    reviews.finish_scan(&scan);
    let (sources, version, _) = reviews.evidence(&id, Seq(515)).unwrap();
    assert_eq!(sources, [Seq(2), Seq(515)]);
    assert_eq!(version, Some(Seq(515)));
    reviews.observe(&entry(516, ThreadEvent::LogEntryUnreadable));
    let (_, version, _) = reviews.evidence(&id, Seq(515)).unwrap();
    assert_eq!(version, None);
    reviews.issued(&id, version);
    assert!(!reviews.current(&id, Some(Seq(516)), false));
}

#[test]
fn a_new_deferred_version_invalidates_only_existing_reviews_of_that_tool() {
    let mut reviews = Reviews::default();
    let id = PermissionId::new("permission");
    reviews.observe(&entry(1, call("tool")));
    reviews.observe(&entry(2, request()));
    reviews.issued(&id, Some(Seq(2)));
    assert!(reviews.current(&id, Some(Seq(2)), false));

    let next = ToolCallUpdate::new(ToolCallId::new("tool"));
    let mut deferred = next.clone();
    deferred.retention = Some(ToolOutputRetention::Edit(std::sync::Arc::new(next)));
    reviews.observe_deferred_edit(&ThreadEvent::ToolCallUpdate(deferred));
    assert!(reviews.edit_changed(&id));
    assert!(!reviews.current(&id, Some(Seq(2)), false));
    assert_eq!(reviews.evidence(&id, Seq(2)).unwrap().1, None);

    let mut new_request = request();
    let ThreadEvent::PermissionRequest { id: new_id, .. } = &mut new_request else {
        panic!("expected a permission request");
    };
    *new_id = PermissionId::new("new permission");
    let new_id = new_id.clone();
    reviews.observe(&entry(3, new_request));
    let version = reviews.evidence(&new_id, Seq(3)).unwrap().1;
    reviews.issued(&new_id, version);
    assert_eq!(version, Some(Seq(3)));
    assert!(reviews.current(&new_id, version, false));
    assert!(!reviews.current(&id, Some(Seq(2)), false));
}
