use avcode_events::{DelegationState, Harness, PermissionMode, WakeState};
use serde_json::{Value, json};

use crate::{DelegationLedger, DelegationWrite, SavedDelegationLedger};

use super::*;

fn pinned_ledger() -> Value {
    json!({
        "schema_version": 2,
        "requests": [{
            "turn": 2,
            "args": {"client_request_id":"review","task":"Review the replay"},
            "reply": {"Ok":{"type":"delegated","delegation":{
                "id":"d1","title":"Review","selection":{"harness":"codex","model":"prepared-review"},
                "effective_mode":"ask","state":{"type":"running"},"child":"child"
            }}},
            "assignment": {
                "request": {
                    "id":"d1","turn":2,"cohort":2,"client_request_id":"review","tool_call":"d1",
                    "title":"Review","selection":{"harness":"codex","model":"prepared-review"},"requested_mode":"ask"
                },
                "status": {
                    "id":"d1","title":"Review","selection":{"harness":"codex","model":"prepared-review"},"effective_mode":"ask","child":"child",
                    "state":{"type":"settled","result":{"outcome":"completed","excerpt":"Reviewed","truncated":false,"child_end":7}}
                },
                "child_turn":2,"permission_at_request":"ask","reported":true
            }
        },{
            "turn":2,"args":{"client_request_id":"second","task":"A second review"},
            "reply":{"Err":{"code":"limit_reached","message":"A limit was reached."}},"assignment":null
        }],
        "cohorts": [{"turn":2,"automatic_wakes":1,"manual_delivery":false}],
        "wakes": [{"id":"w1","turn":4,"cohort":2,"delegations":["d1"],"state":"delivered"}]
    })
}

#[test]
fn an_unversioned_ledger_round_trips_with_the_pinned_versioned_shape() {
    let dir = tempdir().unwrap();
    let mut store = Store::open(dir.path().join("threads.db")).unwrap();
    let root = store_root(&mut store);
    let expected = pinned_ledger();
    let mut legacy = expected.clone();
    legacy.as_object_mut().unwrap().remove("schema_version");
    insert(&store, &root, &legacy);
    let ledger = load(&store, &root);
    store
        .write_delegation(
            &root,
            &[],
            &DelegationWrite {
                ledger,
                overview: Default::default(),
                child: None,
            },
        )
        .unwrap();
    let stored: String = store
        .connection
        .query_row(
            "SELECT ledger_json FROM delegation_ledgers WHERE parent_id = ?1",
            [root.as_str()],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(serde_json::from_str::<Value>(&stored).unwrap(), expected);
}

#[test]
fn a_supported_ledger_defaults_missing_fields_and_reads_unknown_values() {
    let dir = tempdir().unwrap();
    let mut store = Store::open(dir.path().join("threads.db")).unwrap();
    let root = store_root(&mut store);
    insert(
        &store,
        &root,
        &json!({
            "schema_version": 1,
            "requests": [{"assignment":{
                "status":{"state":{"type":"later_state","details":4},"selection":{"harness":"later_harness"}},
                "extra":true
            }}],
            "wakes":[{"state":"later_state"}],
            "extra":true
        }),
    );
    let ledger = load(&store, &root);
    assert!(ledger.cohorts.is_empty());
    let receipt = &ledger.requests[0];
    assert!(receipt.reply.is_none());
    assert!(receipt.args.task.is_empty());
    let assignment = receipt.assignment.as_ref().unwrap();
    assert_eq!(assignment.status.state, DelegationState::Unknown);
    assert_eq!(assignment.status.selection.harness, Harness::Unknown);
    assert_eq!(assignment.permission_at_request, PermissionMode::Ask);
    assert!(!assignment.reported);
    assert_eq!(ledger.wakes[0].state, WakeState::Unknown);
}

fn store_root(store: &mut Store) -> ThreadId {
    let record = thread_record("root");
    store.create_thread(&record).unwrap();
    record.info.id
}

fn insert(store: &Store, root: &ThreadId, json: &Value) {
    store
        .connection
        .execute(
            "INSERT INTO delegation_ledgers (parent_id, ledger_json) VALUES (?1, ?2)",
            (root.as_str(), json.to_string()),
        )
        .unwrap();
}

fn load(store: &Store, root: &ThreadId) -> DelegationLedger {
    let mut rows = store.delegation_ledgers().unwrap();
    assert_eq!(rows.len(), 1);
    let (id, saved) = rows.pop().unwrap();
    assert_eq!(&id, root);
    let (SavedDelegationLedger::Available(ledger) | SavedDelegationLedger::Legacy(ledger)) = saved
    else {
        panic!("expected a supported ledger, got {saved:?}");
    };
    ledger
}
