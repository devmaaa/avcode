//! Pinned driver events and outcomes used by the live and replay paths.
#![allow(clippy::unwrap_used)]

use avcode_events::{StopReason, ThreadEvent, ToolStatus, UsageLimits, UsageWindow};
use serde_json::json;

#[test]
fn driver_events_round_trip_as_documented_json() {
    for (event, wire) in [
        (
            ThreadEvent::MessageItem { id: "a".into() },
            json!({"type":"message_item","id":"a"}),
        ),
        (
            ThreadEvent::MessageCorrected {
                continued: false,
                id: "a".into(),
                text: "Corrected".into(),
            },
            json!({"type":"message_corrected","id":"a","text":"Corrected"}),
        ),
        (
            ThreadEvent::ModelRefusalRetried {
                retracted: vec!["a".into()],
                continued: false,
            },
            json!({"type":"model_refusal_retried","retracted":["a"]}),
        ),
        (
            ThreadEvent::ModelRefusalRetried {
                retracted: vec!["b".into()],
                continued: true,
            },
            json!({"type":"model_refusal_retried","retracted":["b"],"continued":true}),
        ),
        (
            ThreadEvent::AnswerRetracted { id: "a".into() },
            json!({"type":"answer_retracted","id":"a"}),
        ),
        (
            ThreadEvent::HarnessConversationCleared,
            json!({"type":"harness_conversation_cleared"}),
        ),
        (
            ThreadEvent::ReasoningLevelCleared,
            json!({"type":"reasoning_level_cleared"}),
        ),
        (
            ThreadEvent::NativeSubagentLinked {
                id: "tool-a".into(),
                harness_session: "session-a".into(),
                task: "task-a".into(),
            },
            json!({"type":"native_subagent_linked","id":"tool-a","harness_session":"session-a","task":"task-a"}),
        ),
        (
            ThreadEvent::TurnProgress { stalled: true },
            json!({"type":"turn_progress","stalled":true}),
        ),
        (
            ThreadEvent::TurnProgress { stalled: false },
            json!({"type":"turn_progress","stalled":false}),
        ),
        (
            ThreadEvent::UsageLimits(UsageLimits {
                primary: Some(UsageWindow {
                    used_percent: Some(98.25),
                    window_minutes: Some(300),
                    reset_at_ms: Some(1_791_001_700_000),
                }),
                secondary: None,
            }),
            json!({"type":"usage_limits","primary":{
                "used_percent":98.25,"window_minutes":300,"reset_at_ms":1791001700000_u64
            }}),
        ),
    ] {
        assert_eq!(serde_json::to_value(&event).unwrap(), wire);
        assert_eq!(serde_json::from_value::<ThreadEvent>(wire).unwrap(), event);
    }
}

#[test]
fn stop_reasons_distinguish_context_account_and_output_limits() {
    for (reason, wire) in [
        (StopReason::ContextWindowExceeded, "context_window_exceeded"),
        (StopReason::UsageLimit, "usage_limit"),
        (StopReason::MaxTokens, "max_tokens"),
    ] {
        assert_eq!(serde_json::to_value(reason).unwrap(), wire);
        assert_eq!(
            serde_json::from_value::<StopReason>(json!(wire)).unwrap(),
            reason
        );
    }
}

#[test]
fn tool_outcomes_stay_distinct_and_terminal() {
    for (status, wire) in [
        (ToolStatus::Declined, "declined"),
        (ToolStatus::Stopped, "stopped"),
        (ToolStatus::Unresolved, "unresolved"),
        (ToolStatus::Failed, "failed"),
    ] {
        assert_eq!(serde_json::to_value(status).unwrap(), wire);
        assert_eq!(
            serde_json::from_value::<ToolStatus>(json!(wire)).unwrap(),
            status
        );
        assert!(status.is_finished());
    }
}

#[test]
fn failed_turn_classifications_and_stalled_activity_are_pinned() {
    use avcode_events::{ThreadActivity, TurnFailure};

    for (failure, kind) in [
        (TurnFailure::SignIn, "sign_in"),
        (TurnFailure::DiscoveryStale, "discovery_stale"),
        (TurnFailure::SelectionChanged, "selection_changed"),
        (TurnFailure::UpdateNeeded, "update_needed"),
    ] {
        let wire = json!({"type":"turn_end","reason":"failed","failure":kind});
        let event = ThreadEvent::TurnEnd {
            reason: StopReason::Failed,
            failure: Some(failure),
            detail: None,
            stop_origin: None,
        };
        assert_eq!(serde_json::to_value(&event).unwrap(), wire);
        assert_eq!(serde_json::from_value::<ThreadEvent>(wire).unwrap(), event);
    }
    for (wire, expected) in [
        (json!({}), None),
        (json!({"failure":"future"}), Some(TurnFailure::Unknown)),
    ] {
        let mut wire = wire;
        wire["type"] = json!("turn_end");
        wire["reason"] = json!("failed");
        assert!(
            matches!(serde_json::from_value::<ThreadEvent>(wire).unwrap(),
            ThreadEvent::TurnEnd { failure, .. } if failure == expected)
        );
    }
    assert_eq!(
        serde_json::to_value(ThreadActivity::Stalled).unwrap(),
        json!("stalled")
    );
}

#[test]
fn the_event_model_documents_turn_progress_corrections_and_review() {
    let architecture = include_str!("../../../docs/architecture.md");
    for event in [
        "Turn context",
        "Message item, thought item",
        "Message corrected, thought corrected",
        "Model refusal retried",
        "Proposed plan chunk",
        "Usage limits",
        "Turn progress",
    ] {
        let row = format!("| {event} |");
        assert!(
            architecture.lines().any(|line| line.starts_with(&row)),
            "missing event table row for {event}"
        );
    }
    for term in ["stopped", "declined", "unresolved", "terminal omission"] {
        assert!(architecture.contains(term), "missing tool outcome {term}");
    }
    let event_source = include_str!("../src/thread_event.rs");
    assert!(
        event_source
            .lines()
            .take_while(|line| !line.starts_with("pub enum ThreadEvent"))
            .any(|line| line.contains("[`ThreadEvent::TurnContext`]"))
    );
    let context = include_str!("../../../CONTEXT.md");
    for term in ["Answer item", "Stalled turn", "Turn context", "Usage limit"] {
        assert!(
            context.contains(&format!("**{term}**")),
            "missing vocabulary for {term}"
        );
    }
    let stalled = include_str!("../../../docs/adr/0012-report-quiet-turns-without-ending-them.md");
    assert!(
        stalled.contains("Each driver owns its timer")
            && stalled.contains("saved as turn progress")
    );
    let payloads = include_str!("../../../docs/adr/0014-saved-tool-payloads.md");
    assert!(payloads.contains("8 MiB") && payloads.contains("bound the reader enforces"));
}
