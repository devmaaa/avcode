//! The serialized form of the boundary types. Thread logs written today must
//! read in every later avcode, so these tests pin the JSON exactly; a change
//! that breaks one of them breaks old logs.

// Helpers in a test file fail the test by panicking; that is their job.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use avcode_events::{
    Command, DiscoveryFailure, DiscoveryResult, DriverSpec, EngineEvent, Harness, HarnessDiscovery,
    Installation, LoginKind, LoginState, PermissionId, PermissionMode, PermissionModeCause,
    PermissionOptionId, PermissionOutcome, PermissionResolver, ProbeFailure, ProbeIoKind,
    RejectionKind, RequestId, Seq, StopReason, ThreadEvent, ThreadId, ThreadLogEntry, ToolCall,
    ToolCallContent, ToolCallId, ToolCallUpdate, ToolKind, ToolStatus, VersionState,
};
use serde_json::{Value, json};

#[test]
fn local_tool_server_notices_keep_their_wire_shape() {
    for (event, expected) in [
        (
            ThreadEvent::ToolServerUnavailable,
            json!({"type":"tool_server_unavailable"}),
        ),
        (
            ThreadEvent::ToolServerPermissionAllowed {
                tool: "avcode_delegate".into(),
            },
            json!({"type":"tool_server_permission_allowed","tool":"avcode_delegate"}),
        ),
    ] {
        assert_eq!(serde_json::to_value(&event).unwrap(), expected);
        assert_eq!(
            serde_json::from_value::<ThreadEvent>(expected).unwrap(),
            event
        );
    }
}

#[test]
fn round_five_thread_entries_keep_their_structured_fields() {
    for value in [
        json!({"type":"turn_end","reason":"cancelled","stop_origin":"subtree_stop"}),
        json!({"type":"working_folder_rebound","working_directory":"/project/new"}),
        json!({"type":"native_subagent_entry","id":"child","owning_turn_start":4,
               "item":{"type":"message_chunk","text":"late answer"}}),
        json!({"type":"native_timeline_gap","id":"child","reason":"missing_turn_start"}),
        json!({"type":"permission_request","id":"approve","tool_call":"tool","options":[],
               "target":{"type":"network_host","host":"example.org"}}),
        json!({"type":"delegation_changed","delegation":"request","state":{"type":"rejected",
               "error":{"code":"limit_reached","message":"Limit reached.","refusal":"per_harness"}}}),
        json!({"type":"delegation_requested","id":"request","turn":2,"cohort":2,
               "client_request_id":"external","tool_call":"tool","title":"Read this",
               "selection":{"harness":"codex","model":"prepared-review"},"requested_mode":"full_access",
               "assignment":"Read this file","effective_mode":"ask","mode_narrowing":"parent"}),
        json!({"type":"delegation_wake_changed","id":"wake","turn":15,"cohort":2,
               "delegations":["a"],"state":"dispatched"}),
        json!({"type":"delegation_wake_changed","id":"wake","cohort":2,
               "delegations":["a"],"state":"deferred","deferral":"automatic_wake_limit"}),
        json!({"type":"delegation_wake_changed","id":"wake","turn":15,"cohort":2,
               "delegations":["a"],"state":"failed","failure":"driver_failed"}),
    ] {
        let event: ThreadEvent = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(serde_json::to_value(event).unwrap(), value);
    }
}

#[test]
fn structured_tool_content_round_trips() {
    for value in [
        json!({"type":"truncated","original_bytes":80000,"omitted_bytes":79000}),
        json!({"type":"terminal","output":"failed","exit_code":3}),
        json!({"type":"diff","path":"new","old_text":"old","new_text":"new",
               "operation":{"type":"renamed","from_path":"old"},
               "unified_patch":"@@ -8 +9 @@\n-old\n+new\n\\ No newline at end of file\n"}),
        json!({"type":"binary_diff","path":"image.png","operation":{"type":"modified"},
               "old_size_bytes":9,"new_size_bytes":10}),
    ] {
        let content: ToolCallContent = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(serde_json::to_value(content).unwrap(), value);
    }
}

#[test]
fn rebind_working_folder_is_a_correlated_command() {
    let value = json!({"type":"rebind_working_folder","thread":"thread",
                       "working_directory":"/project/new","request":42});
    let command: Command = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(serde_json::to_value(command).unwrap(), value);
}

fn round_trip<T>(value: &T) -> Value
where
    T: serde::Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
{
    let json = serde_json::to_value(value).expect("serializes");
    let back: T = serde_json::from_value(json.clone()).expect("deserializes");
    assert_eq!(&back, value);
    json
}

#[test]
fn turn_control_and_stream_recovery_have_a_fixed_shape() {
    let thread = ThreadId::new("t1");
    assert_eq!(
        round_trip(&Command::CancelStartThread {
            start: RequestId(1),
            request: RequestId(2)
        }),
        json!({"type":"cancel_start_thread","start":1,"request":2})
    );
    assert_eq!(
        round_trip(&EngineEvent::PromptAccepted {
            thread: thread.clone(),
            request: RequestId(1),
            seq: Seq(2)
        }),
        json!({"type":"prompt_accepted","thread":"t1","request":1,"seq":2})
    );
    assert_eq!(
        round_trip(&EngineEvent::TurnStopAccepted {
            thread: Some(thread),
            request: RequestId(3)
        }),
        json!({"type":"turn_stop_accepted","thread":"t1","request":3})
    );
    assert_eq!(
        round_trip(&EngineEvent::TurnStopAccepted {
            thread: None,
            request: RequestId(2)
        }),
        json!({"type":"turn_stop_accepted","request":2})
    );
    assert_eq!(
        round_trip(&RejectionKind::TurnFinishing),
        json!("turn_finishing")
    );
    assert_eq!(
        round_trip(&EngineEvent::ThreadStreamLagged),
        json!({"type":"thread_stream_lagged"})
    );
}

#[test]
fn usage_records_a_harness_total_and_reads_older_logs() {
    let usage = avcode_events::Usage {
        input_tokens: Some(40),
        output_tokens: Some(5),
        total_tokens: Some(48),
        ..avcode_events::Usage::default()
    };
    assert_eq!(
        round_trip(&ThreadEvent::Usage(usage)),
        json!({"type":"usage","input_tokens":40,"output_tokens":5,"total_tokens":48})
    );
    let older: ThreadEvent =
        serde_json::from_value(json!({"type":"usage","input_tokens":40,"output_tokens":5}))
            .unwrap();
    assert!(matches!(
        older,
        ThreadEvent::Usage(avcode_events::Usage {
            total_tokens: None,
            ..
        })
    ));
}

#[test]
fn thread_events_have_a_fixed_shape() {
    assert_eq!(
        round_trip(&ThreadEvent::HarnessSessionReset),
        json!({ "type": "harness_session_reset" })
    );
    assert_eq!(
        round_trip(&ThreadEvent::ThreadModelReported {
            model: "example-model".into()
        }),
        json!({ "type": "thread_model_reported", "model": "example-model" })
    );
    assert_eq!(
        round_trip(&ThreadEvent::MessageChunk {
            text: "**bo".into()
        }),
        json!({ "type": "message_chunk", "text": "**bo" })
    );

    let mut call = ToolCall::new(ToolCallId::new("t1"), "Read main.rs", ToolKind::Read);
    call.raw_input = Some(r#"{"path":"main.rs"}"#.into());
    assert_eq!(
        round_trip(&ThreadEvent::ToolCall(call)),
        json!({
            "type": "tool_call",
            "id": "t1",
            "title": "Read main.rs",
            "kind": "read",
            "status": "pending",
            "raw_input": "{\"path\":\"main.rs\"}",
        })
    );

    let update = ToolCallUpdate::new(ToolCallId::new("t1"))
        .status(ToolStatus::InProgress)
        .content(vec![ToolCallContent::Terminal {
            exit_code: None,
            output: "ok".into(),
        }]);
    assert_eq!(
        round_trip(&ThreadEvent::ToolCallUpdate(update)),
        json!({
            "type": "tool_call_update",
            "id": "t1",
            "status": "in_progress",
            "content": [{ "type": "terminal", "output": "ok" }],
        })
    );

    assert_eq!(
        round_trip(&ThreadEvent::PermissionResolved {
            id: PermissionId::new("p1"),
            outcome: PermissionOutcome::Selected {
                option: PermissionOptionId::new("allow"),
            },
            by: PermissionResolver::Person,
        }),
        json!({
            "type": "permission_resolved",
            "id": "p1",
            "outcome": { "outcome": "selected", "option": "allow" },
        })
    );

    assert_eq!(
        round_trip(&ThreadEvent::TurnEnd {
            failure: None,
            stop_origin: None,
            reason: StopReason::Cancelled,
            detail: None,
        }),
        json!({ "type": "turn_end", "reason": "cancelled" })
    );
}

#[test]
fn engine_events_and_commands_have_a_fixed_shape() {
    let entry = ThreadLogEntry {
        seq: Seq(7),
        time_ms: 1_700_000_000_000,
        event: ThreadEvent::ThoughtChunk { text: "hm".into() },
    };
    assert_eq!(
        round_trip(&EngineEvent::Thread {
            thread: ThreadId::new("th"),
            entry,
        }),
        json!({
            "type": "thread",
            "thread": "th",
            "entry": {
                "seq": 7,
                "time_ms": 1_700_000_000_000_u64,
                "event": { "type": "thought_chunk", "text": "hm" },
            },
        })
    );

    assert_eq!(
        round_trip(&Command::StartThread {
            choice: Default::default(),
            initial_prompt: None,
            request: RequestId(3),
            driver: DriverSpec::Scripted {
                script: "markdown-tour".into(),
            },
            parent: None,
            working_directory: None,
            permission_mode: PermissionMode::default(),
        }),
        json!({
            "type": "start_thread",
            "request": 3,
            "driver": { "driver": "scripted", "script": "markdown-tour" },
            "permission_mode": "ask",
        })
    );
}

#[test]
fn a_claude_thread_selects_the_configured_driver() {
    assert_eq!(
        round_trip(&Command::StartThread {
            choice: Default::default(),
            initial_prompt: None,
            request: RequestId(4),
            driver: DriverSpec::Claude,
            parent: None,
            working_directory: Some("/project".into()),
            permission_mode: PermissionMode::ReadOnly,
        }),
        json!({
            "type": "start_thread",
            "request": 4,
            "driver": { "driver": "claude" },
            "working_directory": "/project",
            "permission_mode": "read_only",
        }),
    );
}

#[test]
fn permission_modes_have_a_fixed_shape() {
    let names = [
        "read_only",
        "ask",
        "accept_edits",
        "auto_review",
        "full_access",
    ];
    for (mode, name) in PermissionMode::ALL.iter().zip(names) {
        assert_eq!(round_trip(mode), json!(name));
    }
    assert_eq!(round_trip(&PermissionModeCause::Parent), json!("parent"));
    assert_eq!(
        round_trip(&ThreadEvent::PermissionModeChanged {
            requested: PermissionMode::AutoReview,
            effective: PermissionMode::AcceptEdits,
            cause: PermissionModeCause::Person,
        }),
        json!({
            "type": "permission_mode_changed",
            "requested": "auto_review",
            "effective": "accept_edits",
            "cause": "person",
        })
    );
    assert_eq!(
        round_trip(&Command::SetPermissionMode {
            request: None,
            thread: ThreadId::new("a"),
            mode: PermissionMode::FullAccess,
        }),
        json!({ "type": "set_permission_mode", "thread": "a", "mode": "full_access" })
    );
    assert_eq!(
        round_trip(&ThreadEvent::PermissionResolved {
            id: PermissionId::new("p2"),
            outcome: PermissionOutcome::Cancelled,
            by: PermissionResolver::Mode,
        }),
        json!({
            "type": "permission_resolved",
            "id": "p2",
            "outcome": { "outcome": "cancelled" },
            "by": "mode",
        })
    );
    assert_eq!(
        round_trip(&ThreadEvent::PermissionRequest {
            target: None,
            id: PermissionId::new("p3"),
            tool_call: ToolCallId::new("t1"),
            options: Vec::new(),
            grant: Some("Bash(npm test)".into()),
            subagent: None,
        }),
        json!({
            "type": "permission_request",
            "id": "p3",
            "tool_call": "t1",
            "options": [],
            "grant": "Bash(npm test)",
        })
    );
    assert_eq!(round_trip(&DriverSpec::Codex), json!({ "driver": "codex" }));
    assert_eq!(
        round_trip(&DriverSpec::Antigravity),
        json!({ "driver": "antigravity" })
    );
}

#[test]
fn native_subagent_wire_format_keeps_old_lifecycle_and_permissions_readable() {
    use avcode_events::{NativeSubagentItem, SubagentStatus};

    let old = json!({"type":"subagent","id":"child","status":"running"});
    let event: ThreadEvent = serde_json::from_value(old.clone()).expect("old lifecycle");
    assert_eq!(
        event,
        ThreadEvent::Subagent {
            id: "child".into(),
            status: SubagentStatus::Running,
            title: None,
            parent: None,
            tool_call: None,
        }
    );
    assert_eq!(round_trip(&event), old);
    assert_eq!(
        round_trip(&ThreadEvent::Subagent {
            id: "child".into(),
            status: SubagentStatus::Cancelled,
            title: Some("Inspect tests".into()),
            parent: Some("coordinator".into()),
            tool_call: Some(ToolCallId::new("spawn")),
        }),
        json!({"type":"subagent","id":"child","status":"cancelled",
               "title":"Inspect tests","parent":"coordinator","tool_call":"spawn"})
    );
    let old = json!({"type":"permission_request","id":"p1","tool_call":"read","options":[]});
    let event: ThreadEvent = serde_json::from_value(old.clone()).expect("old permission");
    assert!(matches!(
        event,
        ThreadEvent::PermissionRequest { subagent: None, .. }
    ));
    assert_eq!(round_trip(&event), old);
    assert_eq!(
        round_trip(&ThreadEvent::PermissionRequest {
            target: None,
            id: PermissionId::new("p1"),
            tool_call: ToolCallId::new("read"),
            options: Vec::new(),
            grant: None,
            subagent: Some("child".into()),
        }),
        json!({"type":"permission_request","id":"p1","tool_call":"read",
               "options":[],"subagent":"child"})
    );
    assert_eq!(
        round_trip(&ThreadEvent::NativeSubagentEntry {
            owning_turn_start: None,
            id: "child".into(),
            item: NativeSubagentItem::ThoughtChunk {
                text: "Check tests".into()
            },
        }),
        json!({"type":"native_subagent_entry","id":"child",
               "item":{"type":"thought_chunk","text":"Check tests"}})
    );
    let future: ThreadEvent = serde_json::from_value(json!({
        "type":"native_subagent_entry","id":"child",
        "item":{"type":"future_activity","extra":{"anything":true}}
    }))
    .expect("new inner item");
    assert_eq!(
        future,
        ThreadEvent::NativeSubagentEntry {
            owning_turn_start: None,
            id: "child".into(),
            item: NativeSubagentItem::Unknown
        }
    );
}

#[test]
fn older_logs_read_with_the_new_fields_absent() {
    let resolved: ThreadEvent = serde_json::from_value(json!({
        "type": "permission_resolved",
        "id": "p1",
        "outcome": { "outcome": "cancelled" },
    }))
    .expect("reads");
    assert_eq!(
        resolved,
        ThreadEvent::PermissionResolved {
            id: PermissionId::new("p1"),
            outcome: PermissionOutcome::Cancelled,
            by: PermissionResolver::Person,
        }
    );
    let mode: PermissionMode = serde_json::from_value(json!("something_newer")).expect("reads");
    assert_eq!(mode, PermissionMode::Unknown);
}

#[test]
fn unknown_variants_read_as_unknown() {
    let event: ThreadEvent =
        serde_json::from_value(json!({ "type": "hologram", "colour": "teal" })).unwrap();
    assert_eq!(event, ThreadEvent::Unknown);

    let event: EngineEvent = serde_json::from_value(json!({ "type": "weather" })).unwrap();
    assert_eq!(event, EngineEvent::Unknown);

    let command: Command = serde_json::from_value(json!({ "type": "dance" })).unwrap();
    assert_eq!(command, Command::Unknown);

    let call: ToolCall = serde_json::from_value(json!({
        "id": "t1",
        "title": "Teleport",
        "kind": "teleport",
        "status": "quantum",
        "content": [{ "type": "hologram" }],
    }))
    .unwrap();
    assert_eq!(call.kind, ToolKind::Other);
    assert_eq!(call.status, ToolStatus::Unknown);
    assert_eq!(call.content, vec![ToolCallContent::Unknown]);

    let reason: StopReason = serde_json::from_value(json!("ran_out_of_coffee")).unwrap();
    assert_eq!(reason, StopReason::Unknown);
}

#[test]
fn unknown_fields_are_ignored_and_missing_optional_fields_default() {
    let event: ThreadEvent = serde_json::from_value(json!({
        "type": "tool_call",
        "id": "t1",
        "title": "Run tests",
        "added_in_a_later_version": [1, 2, 3],
    }))
    .unwrap();
    let ThreadEvent::ToolCall(call) = event else {
        panic!("expected a tool call, got {event:?}");
    };
    assert_eq!(call.kind, ToolKind::Other);
    assert_eq!(call.status, ToolStatus::Pending);
    assert!(call.content.is_empty());
    assert!(call.raw_output.is_none());
}

#[test]
fn tool_call_updates_replace_only_present_fields() {
    let mut call = ToolCall::new(ToolCallId::new("t1"), "Edit lib.rs", ToolKind::Edit);
    call.apply(&ToolCallUpdate::new(ToolCallId::new("t1")).status(ToolStatus::InProgress));
    assert_eq!(call.status, ToolStatus::InProgress);
    assert_eq!(call.title, "Edit lib.rs");

    let content = vec![ToolCallContent::Text {
        text: "done".into(),
    }];
    call.apply(
        &ToolCallUpdate::new(ToolCallId::new("t1"))
            .status(ToolStatus::Completed)
            .content(content.clone()),
    );
    assert_eq!(call.status, ToolStatus::Completed);
    assert_eq!(call.content, content);
    assert!(call.status.is_finished());
}

#[test]
fn saved_thread_listing_and_save_failures_have_a_fixed_shape() {
    use avcode_events::{ThreadInfo, ThreadSummary};

    let request = RequestId(8);
    assert_eq!(
        round_trip(&Command::ListThreads {
            include_archived: false,
            request
        }),
        json!({ "type": "list_threads", "request": 8 })
    );
    let id = ThreadId::new("child");
    assert_eq!(
        round_trip(&EngineEvent::ThreadList {
            request,
            threads: vec![ThreadSummary {
                working_directory: Some("/project".into()),
                model: Some("sonnet".into()),
                permission_mode: PermissionMode::AcceptEdits,
                updated_at_ms: 20,
                active_step: Some("Read file".into()),
                activity_order: 0,
                ..ThreadSummary::new(
                    ThreadInfo {
                        id: id.clone(),
                        parent: Some(ThreadId::new("root")),
                        driver: DriverSpec::Claude,
                    },
                    "Read the greeting".into(),
                    10
                )
            }],
        }),
        json!({
            "type": "thread_list",
            "request": 8,
            "threads": [{
                "id": "child", "parent": "root", "driver": { "driver": "claude" },
                "title": "Read the greeting", "model": "sonnet", "working_directory": "/project",
                "permission_mode": "accept_edits",
                "created_at_ms": 10, "updated_at_ms": 20,
                "active_step": "Read file"
            }],
        })
    );
    assert_eq!(
        round_trip(&EngineEvent::ThreadSaveFailed {
            thread: id,
            reason: "database locked".into()
        }),
        json!({ "type": "thread_save_failed", "thread": "child", "reason": "database locked" })
    );
}

#[test]
fn discovery_has_a_fixed_shape() {
    assert_eq!(
        round_trip(&Command::DiscoverHarnesses),
        json!({ "type": "discover_harnesses" })
    );
    for (result, expected) in [
        (DiscoveryResult::Disabled, json!({ "type": "disabled" })),
        (
            DiscoveryResult::Failed {
                reason: DiscoveryFailure::RelativeHome,
                harnesses: vec![],
            },
            json!({ "type": "failed", "reason": "relative_home" }),
        ),
        (
            DiscoveryResult::Failed {
                reason: DiscoveryFailure::ProbeDirectoryUnavailable,
                harnesses: vec![],
            },
            json!({ "type": "failed", "reason": "probe_directory_unavailable" }),
        ),
    ] {
        assert_eq!(
            round_trip(&EngineEvent::DiscoveryFinished { result }),
            json!({ "type": "discovery_finished", "result": expected })
        );
    }

    let installation = Installation {
        executable: "/example/bin/claude".into(),
        real_path: "/example/claude".into(),
        version: VersionState::Known {
            version: "2.1.118".into(),
        },
        login: LoginState::SignedIn {
            kind: LoginKind::SubscriptionLogin,
        },
        readiness: avcode_events::Readiness::Ready,
    };
    assert_eq!(
        round_trip(&EngineEvent::DiscoveryFinished {
            result: DiscoveryResult::Completed {
                warning: None,
                harnesses: vec![
                    HarnessDiscovery {
                        harness: Harness::ClaudeCode,
                        installations: vec![installation],
                        selected: Some(0),
                        ..HarnessDiscovery::default()
                    },
                    HarnessDiscovery {
                        harness: Harness::Codex,
                        installations: vec![],
                        ..HarnessDiscovery::default()
                    },
                ],
            },
        }),
        json!({
            "type": "discovery_finished",
            "result": { "type": "completed", "harnesses": [
                { "harness": "claude_code", "selected": 0, "installations": [{
                    "executable": "/example/bin/claude", "real_path": "/example/claude",
                    "version": { "type": "known", "version": "2.1.118" },
                    "login": { "type": "signed_in", "kind": "subscription_login" },
                    "readiness": { "type": "ready" },
                }] },
                { "harness": "codex", "installations": [] },
            ] },
        })
    );
    assert_eq!(
        round_trip(&LoginState::NotSignedIn),
        json!({ "type": "not_signed_in" })
    );
    assert_eq!(
        round_trip(&VersionState::CouldNotTell {
            reason: ProbeFailure::Spawn {
                kind: ProbeIoKind::PermissionDenied
            },
        }),
        json!({ "type": "could_not_tell", "reason": { "type": "spawn", "kind": "permission_denied" } })
    );
    assert_eq!(
        round_trip(&LoginState::CouldNotTell {
            reason: ProbeFailure::UnexpectedExit { code: Some(6) }
        }),
        json!({ "type": "could_not_tell", "reason": { "type": "unexpected_exit", "code": 6 } })
    );
}

#[test]
fn unknown_discovery_values_keep_the_rest_of_the_picture() {
    let event: EngineEvent = serde_json::from_value(json!({
        "type": "discovery_finished",
        "result": { "type": "completed", "harnesses": [{
            "harness": "future_harness", "installations": [{
                "executable": "/example/future", "real_path": "/example/future",
                "version": { "type": "new_version_status", "parts": [1, 2] },
                "login": { "type": "could_not_tell", "reason": { "type": "new_failure", "payload": true } },
            }],
        }] },
    })).unwrap();
    let EngineEvent::DiscoveryFinished {
        result: DiscoveryResult::Completed { harnesses, .. },
    } = event
    else {
        panic!("expected a discovery result, got {event:?}");
    };
    assert_eq!(harnesses[0].harness, Harness::Unknown);
    let installation = harnesses[0].preferred().unwrap();
    assert_eq!(installation.version, VersionState::Unknown);
    assert_eq!(
        installation.login,
        LoginState::CouldNotTell {
            reason: ProbeFailure::Unknown
        }
    );
    let future_kind: LoginState =
        serde_json::from_value(json!({ "type": "signed_in", "kind": "future" })).unwrap();
    assert_eq!(
        future_kind,
        LoginState::SignedIn {
            kind: LoginKind::Unknown
        }
    );
    let no_kind: LoginState = serde_json::from_value(json!({ "type": "signed_in" })).unwrap();
    assert_eq!(
        no_kind,
        LoginState::SignedIn {
            kind: LoginKind::Unspecified
        }
    );
}

#[cfg(unix)]
#[test]
fn discovery_preserves_non_utf8_paths() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    let path = OsString::from_vec(b"/example/\xff/claude".to_vec());
    let installation = Installation {
        executable: path.clone().into(),
        real_path: path.into(),
        version: VersionState::Unknown,
        login: LoginState::Unknown,
        readiness: avcode_events::Readiness::Unknown,
    };
    let wire = round_trip(&installation);
    assert_eq!(wire["executable"]["Unix"][9], 255);
}

#[test]
fn rejections_and_waiting_modes_have_a_fixed_shape() {
    assert_eq!(
        round_trip(&EngineEvent::CommandRejected {
            thread: Some(ThreadId::new("a")),
            request: None,
            kind: RejectionKind::PermissionModeUnsupported,
            reason: "no narrower mode".into(),
        }),
        json!({
            "type": "command_rejected",
            "thread": "a",
            "kind": "permission_mode_unsupported",
            "reason": "no narrower mode",
        })
    );
    let older: EngineEvent = serde_json::from_value(json!({
        "type": "command_rejected",
        "reason": "unknown command",
    }))
    .expect("reads");
    assert_eq!(
        older,
        EngineEvent::CommandRejected {
            thread: None,
            request: None,
            kind: RejectionKind::Other,
            reason: "unknown command".into(),
        }
    );
    let newer: RejectionKind = serde_json::from_value(json!("something_newer")).expect("reads");
    assert_eq!(newer, RejectionKind::Other);
    assert_eq!(
        round_trip(&ThreadEvent::PermissionModeWaiting {
            requested: PermissionMode::FullAccess,
        }),
        json!({ "type": "permission_mode_waiting", "requested": "full_access" })
    );
}

#[test]
fn new_thread_management_commands_keep_their_wire_names_and_requests() {
    for wire in [
        json!({"type":"rename_thread","thread":"a","title":"Read tests","request":9}),
        json!({"type":"set_thread_pinned","thread":"a","pinned":true,"request":9}),
        json!({"type":"set_thread_archived","thread":"a","archived":true,"request":9}),
        json!({"type":"delete_thread","thread":"a","request":9}),
        json!({"type":"mark_thread_read","thread":"a","through":3,"request":9}),
        json!({"type":"mark_thread_unread","thread":"a","request":9}),
        json!({"type":"list_threads","include_archived":true,"request":9}),
        json!({"type":"start_thread","driver":{"driver":"codex"},"permission_mode":"ask","initial_prompt":"Go","request":9}),
    ] {
        let command: Command = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(round_trip(&command), wire);
    }
    for mut wire in [
        json!({"type":"send_prompt","thread":"a","text":"Go"}),
        json!({"type":"cancel_turn","thread":"a"}),
        json!({"type":"answer_permission","thread":"a","id":"p3","outcome":{"outcome":"cancelled"}}),
        json!({"type":"replay_thread","thread":"a","after":5}),
        json!({"type":"set_permission_mode","thread":"a","mode":"ask"}),
    ] {
        let old: Command = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(round_trip(&old), wire);
        wire["request"] = json!(9);
        let correlated: Command = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(round_trip(&correlated), wire);
    }
}

#[test]
fn activity_and_deletions_have_a_fixed_shape() {
    use avcode_events::{ThreadActivity, ThreadSummary};

    let wire = json!({
        "type":"thread_summary_changed",
        "summary":{
            "id":"a", "driver":{"driver":"codex"}, "title":"Run tests", "permission_mode":"ask",
            "created_at_ms":10, "updated_at_ms":15, "activity_order":17, "activity":"waiting_for_permission",
            "unread":true, "pinned":true, "archived":true, "title_is_manual":true,
            "turn_started_at_ms":11, "last_attention_seq":3,
            "pending_permissions":[{"id":"p3","tool_call":"cmd","title":"Run tests","seq":3,"subagent":"child",
                "options":[{"id":"allow","label":"Allow","kind":"allow_once"}]}]
        }
    });
    let event: EngineEvent = serde_json::from_value(wire.clone()).unwrap();
    assert_eq!(round_trip(&event), wire);
    assert_eq!(
        round_trip(&EngineEvent::ThreadDeleted {
            thread: ThreadId::new("a")
        }),
        json!({"type":"thread_deleted","thread":"a"}),
    );
    let old: ThreadSummary = serde_json::from_value(json!({
        "id":"a", "driver":{"driver":"codex"}, "title":"Run tests", "created_at_ms":10, "updated_at_ms":15
    })).unwrap();
    assert_eq!(old.activity, ThreadActivity::Idle);
    assert_eq!(old.activity_order, 0);
    assert!(old.pending_permissions.is_empty());
    assert!(old.last_attention_seq.is_none() && old.turn_started_at_ms.is_none());
    assert!(!old.unread && !old.pinned && !old.archived && !old.title_is_manual);
    assert_eq!(
        serde_json::from_value::<ThreadActivity>(json!("future_activity")).unwrap(),
        ThreadActivity::Unknown
    );
    assert_eq!(round_trip(&StopReason::Interrupted), json!("interrupted"));
    assert!(StopReason::Cancelled.is_interrupted(Some(
        "The previous turn was interrupted before it could finish."
    )));
    assert!(!StopReason::Cancelled.is_interrupted(None));
    assert_eq!(
        round_trip(&RejectionKind::ThreadArchived),
        json!("thread_archived")
    );
    assert_eq!(
        round_trip(&RejectionKind::SubtreeTurnRunning),
        json!("subtree_turn_running")
    );
}

#[test]
fn replay_pages_and_recovery_markers_have_a_fixed_shape() {
    use avcode_events::{ReplayGap, ReplayPage, ThreadLogPage};

    let legacy = json!({"type":"replay_thread", "thread":"thread", "after":7});
    let command: Command = serde_json::from_value(legacy.clone()).unwrap();
    assert!(matches!(command, Command::ReplayThread { page: None, .. }));
    assert_eq!(serde_json::to_value(command).unwrap(), legacy);
    assert_eq!(
        serde_json::to_value(Command::ReplayThread {
            thread: ThreadId::new("thread"),
            after: None,
            request: Some(RequestId(9)),
            page: Some(ReplayPage {
                before: Some(Seq(42)),
                limit: 12,
                forward: false
            }),
        })
        .unwrap(),
        json!({
            "type":"replay_thread", "thread":"thread", "request":9,
            "page":{"before":42,"limit":12}
        })
    );
    let reply = EngineEvent::ThreadReplayPage {
        thread: ThreadId::new("thread"),
        request: Some(RequestId(9)),
        page: ThreadLogPage {
            entries: vec![ThreadLogEntry {
                seq: Seq(40),
                time_ms: 12,
                event: ThreadEvent::LogEntryUnreadable,
            }],
            older_before: Some(Seq(40)),
            turn_started_before: Some(Seq(36)),
            turn_open_after: Some(Seq(36)),
            gaps: vec![ReplayGap {
                first: Seq(41),
                last: Seq(41),
            }],
        },
    };
    let expected = json!({
        "type":"thread_replay_page", "thread":"thread", "request":9,
        "page":{
            "entries":[{"seq":40,"time_ms":12,"event":{"type":"log_entry_unreadable"}}],
            "older_before":40,"turn_started_before":36,"turn_open_after":36,
            "gaps":[{"first":41,"last":41}]
        }
    });
    assert_eq!(serde_json::to_value(&reply).unwrap(), expected);
    assert_eq!(
        serde_json::from_value::<EngineEvent>(expected).unwrap(),
        reply
    );
    assert_eq!(
        serde_json::to_value(ThreadEvent::LogEntryTooLarge {
            original_bytes: 900_000
        })
        .unwrap(),
        json!({"type":"log_entry_too_large","original_bytes":900000})
    );
    assert_eq!(
        serde_json::to_value(ToolCallContent::Truncated {
            omitted_bytes: None,
            original_bytes: 900_000
        })
        .unwrap(),
        json!({"type":"truncated","original_bytes":900000})
    );
    assert_eq!(
        serde_json::to_value(RejectionKind::ReplayGap).unwrap(),
        json!("replay_gap")
    );
}

#[test]
fn harness_update_needed_keeps_its_wire_shape() {
    assert_eq!(
        serde_json::to_value(VersionState::UpdateNeeded {
            version: "2.1.280".into(),
            minimum: "2.1.281".into(),
        })
        .unwrap(),
        serde_json::json!({"type":"update_needed","version":"2.1.280","minimum":"2.1.281"})
    );
    assert_eq!(
        serde_json::to_value(RejectionKind::HarnessUpdateNeeded).unwrap(),
        "harness_update_needed"
    );
}

#[test]
fn permission_answers_pin_the_optional_review_sequence_and_changed_reason() {
    let legacy = json!({
        "type": "answer_permission", "thread": "thread", "id": "permission",
        "outcome": {"outcome": "selected", "option": "allow"}, "request": 2
    });
    for reviewed in [None, Some(Seq(18))] {
        let mut expected = legacy.clone();
        if let Some(seq) = reviewed {
            expected["reviewed_through"] = json!(seq.0);
        }
        let command = serde_json::from_value::<Command>(expected.clone()).unwrap();
        assert!(
            matches!(command, Command::AnswerPermission { reviewed_through, .. }
            if reviewed_through == reviewed)
        );
        assert_eq!(serde_json::to_value(&command).unwrap(), expected);
    }
    let failure = json!({
        "type": "command_rejected", "thread": "thread", "request": 2,
        "kind": "permission_review_changed", "reason": "the permission request changed after it was reviewed"
    });
    let event = serde_json::from_value::<EngineEvent>(failure.clone()).unwrap();
    assert!(matches!(
        event,
        EngineEvent::CommandRejected {
            kind: RejectionKind::PermissionReviewChanged,
            ..
        }
    ));
    assert_eq!(serde_json::to_value(event).unwrap(), failure);
}

#[test]
fn stop_facts_declined_requests_and_title_limits_have_a_fixed_shape() {
    use avcode_events::{DriverSpec, ThreadInfo, ThreadSummary};

    assert_eq!(
        round_trip(&ThreadEvent::TurnStopRequested),
        json!({ "type": "turn_stop_requested" })
    );
    assert_eq!(
        round_trip(&ThreadEvent::PermissionDeclinedAtLimit {
            tool_call: ToolCallId::new("t1"),
            subagent: None,
        }),
        json!({ "type": "permission_declined_at_limit", "tool_call": "t1" })
    );
    assert_eq!(
        round_trip(&ThreadEvent::PermissionDeclinedAtLimit {
            tool_call: ToolCallId::new("t1"),
            subagent: Some("helper".into()),
        }),
        json!({ "type": "permission_declined_at_limit", "tool_call": "t1", "subagent": "helper" })
    );
    assert_eq!(
        serde_json::to_value(RejectionKind::TitleTooLong).unwrap(),
        json!("title_too_long")
    );
    assert_eq!(
        serde_json::to_value(avcode_events::DelegationRefusal::WaitingLimit).unwrap(),
        json!("waiting_limit")
    );

    let mut summary = ThreadSummary::new(
        ThreadInfo {
            id: ThreadId::new("child"),
            parent: None,
            driver: DriverSpec::Claude,
        },
        "Stopping".into(),
        10,
    );
    let older = round_trip(&summary);
    assert!(
        older.get("stop_requested").is_none(),
        "written only when set"
    );
    summary.stop_requested = true;
    let wire = round_trip(&summary);
    assert_eq!(wire["stop_requested"], json!(true));
    // An older summary and a value a newer avcode wrote read as not requested.
    for value in [None, Some(json!("soon")), Some(json!({ "by": "person" }))] {
        let mut record = older.clone();
        if let Some(value) = value {
            record["stop_requested"] = value;
        }
        let read: ThreadSummary = serde_json::from_value(record).expect("reads");
        assert!(!read.stop_requested);
    }
}

#[test]
fn a_thread_title_is_limited_in_characters() {
    use avcode_events::{MAX_THREAD_TITLE_CHARS, title_fits};

    assert_eq!(MAX_THREAD_TITLE_CHARS, 120);
    assert!(title_fits(&"é".repeat(120)), "240 bytes, 120 characters");
    assert!(!title_fits(&"é".repeat(121)));
    assert!(title_fits(""));
}

#[test]
fn a_failed_save_leaves_a_dead_turn_that_neither_waits_nor_stops() {
    use avcode_events::{DriverSpec, ThreadActivity, ThreadInfo, ThreadSummary};

    let mut summary = ThreadSummary::new(
        ThreadInfo {
            id: ThreadId::new("child"),
            parent: None,
            driver: DriverSpec::Claude,
        },
        "Stopping".into(),
        10,
    );
    summary.activity = ThreadActivity::Running;
    summary.stop_requested = true;
    summary.turn_started_at_ms = Some(10);
    summary.active_step = Some("Read file".into());
    summary.mark_save_failed();
    assert_eq!(summary.activity, ThreadActivity::Failed);
    assert!(!summary.stop_requested);
    assert_eq!(summary.turn_started_at_ms, None);
    assert_eq!(summary.active_step, None);
}
