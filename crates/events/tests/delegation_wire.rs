//! Pin the additions used in saved delegation history and the tool service.

#![allow(clippy::unwrap_used)]

use avcode_events::{
    Command, Delegate, DelegationAnswer, DelegationCall, DelegationCapabilities, DelegationError,
    DelegationErrorCode, DelegationLimits, EngineEvent, ThreadActivity, ThreadEvent, ThreadSummary,
    ToolKind,
};
use serde_json::{Value, json};

fn pinned<T>(json: &Value) -> T
where
    T: serde::Serialize + serde::de::DeserializeOwned,
{
    let value = T::deserialize(json).unwrap();
    assert_eq!(&serde_json::to_value(&value).unwrap(), json);
    value
}

#[test]
fn existing_person_messages_and_new_engine_messages_keep_distinct_sources() {
    pinned::<ThreadEvent>(&json!({"type":"user_message","text":"Review"}));
    pinned::<ThreadEvent>(&json!({
        "type":"engine_message", "text":"Review the replay",
        "source":{
            "type":"delegated_assignment","parent":"root","delegation":"d1",
            "selection":{"harness":"codex","model":"prepared-review"}
        }
    }));
    pinned::<ThreadEvent>(&json!({
        "type":"engine_message", "text":"Results",
        "source":{"type":"delegation_results","wake":"w1","delegations":["d1"]}
    }));
    let unknown = serde_json::from_value::<ThreadEvent>(json!({
        "type":"engine_message","text":"Future provenance","source":{"type":"later","ref":43}
    }))
    .unwrap();
    assert!(matches!(
        unknown,
        ThreadEvent::EngineMessage {
            source: avcode_events::EngineMessageSource::Unknown,
            ..
        }
    ));
}

#[test]
fn delegation_history_preserves_turn_links_and_delivery_state() {
    pinned::<ThreadEvent>(&json!({
        "type":"delegation_requested","id":"d1","turn":2,"cohort":2,"client_request_id":"review",
        "tool_call":"d1","title":"Review","selection":{"harness":"codex","model":"prepared-review"},
        "requested_mode":"ask","working_directory":"/project"
    }));
    pinned::<ThreadEvent>(&json!({
        "type":"delegated_thread_linked","delegation":"d1","child":"child","turn":2,"effective_mode":"ask"
    }));
    pinned::<ThreadEvent>(&json!({
        "type":"delegation_changed","delegation":"d1",
        "state":{"type":"settled","result":{"outcome":"cancelled","excerpt":"partial","truncated":false,"child_end":5}}
    }));
    pinned::<ThreadEvent>(&json!({
        "type":"delegation_wake_changed","id":"w1","turn":11,"cohort":2,"delegations":["d1"],"state":"delivered"
    }));
    pinned::<ThreadEvent>(&json!({"type":"subtree_stop_requested"}));
    assert_eq!(pinned::<ToolKind>(&json!("delegate")), ToolKind::Delegate);
}

#[test]
fn app_commands_and_receipts_are_additive() {
    pinned::<Command>(&json!({"type":"cancel_delegation","parent":"root","delegation":"d1"}));
    pinned::<Command>(&json!({"type":"stop_subtree","root":"root","request":1}));
    pinned::<Command>(&json!({"type":"deliver_delegation_results","parent":"root","request":2}));
    pinned::<EngineEvent>(&json!({
        "type":"subtree_stop_accepted","root":"root","affected":["root","child"],"request":1
    }));
    pinned::<EngineEvent>(&json!({
        "type":"delegation_results_delivery_accepted","parent":"root","wake":"w1","request":2
    }));
    pinned::<EngineEvent>(&json!({
        "type":"delegation_cancelled","parent":"root",
        "delegation":{
            "id":"d1","title":"Review","child":"child",
            "selection":{"harness":"codex","model":"prepared-review"},
            "effective_mode":"ask","state":{"type":"stopping"}
        }
    }));
}

#[test]
fn summary_rows_read_with_or_without_delegation_fields() {
    let old = json!({
        "id":"root","driver":{"driver":"scripted","script":"parent"},
        "title":"Review","created_at_ms":1,"updated_at_ms":2,"permission_mode":"ask"
    });
    let summary = pinned::<ThreadSummary>(&old);
    assert_eq!(summary.delegations, None);
    assert_eq!(summary.activity, ThreadActivity::Idle);
    let mut current = old;
    current["delegations"] = json!({"unfinished":2,"results_waiting":1});
    current["activity"] = json!("waiting_for_children");
    current["delegated_harness"] = json!("claude_code");
    let summary = pinned::<ThreadSummary>(&current);
    assert_eq!(summary.activity, ThreadActivity::WaitingForChildren);
}

#[test]
fn service_arguments_results_and_errors_have_stable_tags() {
    pinned::<Delegate>(&json!({"client_request_id":"once","task":"Review"}));
    for value in [
        json!({"type":"delegate","client_request_id":"once","task":"Review"}),
        json!({"type":"status","delegation":"d1"}),
        json!({"type":"cancel","delegation":"d1"}),
        json!({"type":"capabilities"}),
    ] {
        pinned::<DelegationCall>(&value);
    }
    let capabilities = json!({
        "targets":[{
            "harness":"codex","models":["prepared-review"],"default_model":"prepared-review",
            "permission_modes":["read_only","ask"],"remaining":2
        }],
        "defaults":{"harness":"codex","model":"prepared-review"},
        "permission_ceiling":"ask","limits":{"depth":1,"per_root":3,"app_wide":4,"per_harness":2,"per_cohort":6,"wakes_per_cohort":6},
        "remaining_root":3,"remaining_app":4,"remaining_cohort":6,"remaining_automatic_wakes":6
    });
    let expected = pinned::<DelegationCapabilities>(&capabilities);
    assert_eq!(
        expected.limits,
        DelegationLimits {
            depth: 1,
            per_root: 3,
            app_wide: 4,
            per_harness: 2,
            per_cohort: 6,
            wakes_per_cohort: 6,
        }
    );
    let mut answer = capabilities;
    answer["type"] = json!("capabilities");
    pinned::<DelegationAnswer>(&answer);
    for code in [
        "invalid_argument",
        "no_active_turn",
        "not_found",
        "request_conflict",
        "harness_unavailable",
        "model_unsupported",
        "permission_ceiling",
        "person_refused",
        "limit_reached",
        "storage_unavailable",
    ] {
        pinned::<DelegationError>(&json!({"code":code,"message":"Safe detail"}));
    }
    assert_eq!(
        serde_json::from_value::<DelegationErrorCode>(json!("later")).unwrap(),
        DelegationErrorCode::Unknown
    );
}
