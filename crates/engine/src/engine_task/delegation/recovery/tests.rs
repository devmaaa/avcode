use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use avcode_events::{
    DelegationId, DelegationOutcome, DelegationSelection, DelegationStatus, DelegationWake,
    DriverSpec, EngineEvent, Harness, PermissionMode, Seq, ThreadActivity, ThreadInfo,
    ThreadLogEntry,
};
use avcode_storage::{
    DelegationAssignment, DelegationCohort, DelegationLedger, DelegationReceipt, Store,
    ThreadRecord,
};
use tokio::sync::mpsc;

use super::*;
use crate::delegation::policy::{LIMITS, capacity};
use crate::engine_task::delegation::write;
use crate::event_delivery::channel;
use crate::thread_store::ThreadStore;
use crate::turn_stop::TurnStops;
use crate::{DiscoveryEnvironment, EngineConfig, EngineEvents, ProbeEnvironment, StorageConfig};

const TURN: TurnId = TurnId(Seq::FIRST);

#[tokio::test]
async fn recovery_without_harness_config_settles_child_and_wake_in_one_summary() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.db");
    let parent = seed(&path, "parent", true);
    let (mut engine, mut events, opens, _worker) = engine(&path, None);
    engine.recover_delegations().await;

    assert_recovered(&engine, &parent);
    assert_memory_matches_store(&engine).await;
    assert_eq!(opens.load(Ordering::Relaxed), 0);
    assert!(engine.threads.values().all(Option::is_none));
    assert_full_capacity(&engine, &parent);
    let events = take_events(&mut events);
    assert!(
        events
            .iter()
            .all(|event| !matches!(event, EngineEvent::CommandRejected { .. }))
    );
    let summaries: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            EngineEvent::ThreadSummaryChanged { summary } if summary.info.id == parent => {
                Some(summary)
            }
            _ => None,
        })
        .collect();
    assert_eq!(summaries.len(), 1);
    assert_ne!(summaries[0].activity, ThreadActivity::WaitingForChildren);
    assert_eq!(summaries[0].delegations.unwrap().results_waiting, 1);
}

#[tokio::test]
async fn recovery_also_works_while_discovery_is_pending() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.db");
    let parent = seed(&path, "parent", false);
    let mut inputs = ProbeEnvironment::macos(
        directory.path().to_path_buf(),
        Vec::new(),
        directory.path().to_path_buf(),
    );
    inputs.system_bins.clear();
    let environment = DiscoveryEnvironment::new(inputs);
    let (mut engine, mut events, opens, _worker) = engine(&path, Some(environment));
    // Hold discovery before its first result. Recovery runs before it is started.
    assert!(engine.discovery.claude_config().is_err());
    engine.recover_delegations().await;

    assert_recovered(&engine, &parent);
    assert_full_capacity(&engine, &parent);
    assert_memory_matches_store(&engine).await;
    assert_eq!(opens.load(Ordering::Relaxed), 0);
    assert!(!take_events(&mut events).iter().any(|event| matches!(
        event,
        EngineEvent::CommandRejected { .. } | EngineEvent::DiscoveryFinished { .. }
    )));
}

#[tokio::test]
async fn a_failed_recovery_write_marks_only_its_root_and_preserves_its_ledger() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.db");
    let bad = seed(&path, "bad", true);
    let good = seed(&path, "good", false);
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER reject_recovery BEFORE INSERT ON thread_log
         WHEN NEW.thread_id = 'bad' BEGIN SELECT RAISE(ABORT, 'test write failure'); END;",
        )
        .unwrap();
    let (mut engine, mut events, opens, _worker) = engine(&path, None);
    engine.recover_delegations().await;

    assert_memory_matches_store(&engine).await;
    assert_eq!(
        engine
            .ensure_root_delegation_storage(&bad)
            .unwrap_err()
            .code,
        Code::StorageUnavailable
    );
    assert!(engine.ensure_root_delegation_storage(&good).is_ok());
    assert_recovered(&engine, &good);
    assert!(!engine.ledger(&bad).cohorts[0].manual_delivery);
    assert_eq!(
        engine.store.thread(&bad).await.unwrap().summary().activity,
        ThreadActivity::WaitingForChildren,
    );
    let slots = capacity(
        &engine.ledger(&good),
        engine.delegation.roots.values(),
        TURN,
        Harness::Codex,
    );
    assert_eq!(slots.app, LIMITS.app_wide - 1);
    assert_eq!(slots.root, LIMITS.per_root);
    assert_eq!(engine.store.read_after(&bad, None).await.unwrap().len(), 2);
    assert_eq!(opens.load(Ordering::Relaxed), 0);
    assert!(take_events(&mut events).iter().all(|event| match event {
        EngineEvent::CommandRejected { .. } => false,
        EngineEvent::Thread { thread, .. } => thread != &bad,
        EngineEvent::ThreadSummaryChanged { summary } => summary.info.id != bad,
        _ => true,
    }));
}

#[tokio::test]
async fn a_child_finishing_without_a_parent_task_saves_its_result_and_defers_the_wake() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.db");
    let parent = seed(&path, "parent", false);
    let child = ThreadId::new("parent-child");
    Store::open(&path)
        .unwrap()
        .append(
            &child,
            &ThreadLogEntry {
                seq: Seq(2),
                time_ms: 1,
                event: ThreadEvent::TurnEnd {
                    failure: None,
                    stop_origin: None,
                    reason: StopReason::Completed,
                    detail: None,
                },
            },
        )
        .unwrap();
    let (mut engine, mut events, opens, _worker) = engine(&path, None);
    let SavedDelegationLedger::Available(ledger) = engine
        .store
        .delegation_ledgers()
        .await
        .unwrap()
        .pop()
        .unwrap()
        .1
    else {
        panic!("ledger unavailable")
    };
    engine.delegation.ledger_available = true;
    engine.delegation.roots.insert(parent.clone(), ledger);

    engine
        .delegation_notice(crate::delegation::channel::Notice::Ended(
            Origin {
                thread: child,
                turn: TURN,
            },
            AnswerExcerpt::default().finish(StopReason::Completed, Some(Seq(2))),
        ))
        .await;
    assert_eq!(opens.load(Ordering::Relaxed), 0);
    engine.next_automatic_wake().await;
    assert_eq!(opens.load(Ordering::Relaxed), 1);
    assert!(engine.threads.values().all(Option::is_none));
    assert!(engine.delegation.ready.is_empty());
    assert_memory_matches_store(&engine).await;

    let ledger = engine.ledger(&parent);
    assert!(ledger.cohorts[0].manual_delivery);
    assert_eq!(ledger.cohorts[0].automatic_wakes, 0);
    assert_eq!(ledger.wakes[0].state, WakeState::Deferred);
    assert_eq!(ledger.wakes[0].turn, None);
    let log = engine.store.read_after(&parent, None).await.unwrap();
    assert!(matches!(&log[2..], [
        ThreadLogEntry { seq: Seq(3), event: ThreadEvent::DelegationChanged {
            state: DelegationState::Settled { result }, ..
        }, .. },
        ThreadLogEntry { seq: Seq(4), event: ThreadEvent::DelegationWakeChanged(wake), .. },
    ] if result.outcome == DelegationOutcome::Completed
        && result.child_end == Some(Seq(2))
        && wake == &ledger.wakes[0]));
    assert!(
        !take_events(&mut events)
            .iter()
            .any(|event| matches!(event, EngineEvent::CommandRejected { .. }))
    );
}

fn assert_recovered(engine: &EngineTask, parent: &ThreadId) {
    let ledger = engine.ledger(parent);
    assert!(ledger.cohorts.iter().all(|cohort| cohort.manual_delivery));
    assert!(
        ledger
            .wakes
            .iter()
            .all(|wake| wake.state == WakeState::Deferred)
    );
    assert!(
        matches!(ledger.requests[0].assignment.as_ref().unwrap().status.state,
        DelegationState::Settled { ref result } if result.outcome == DelegationOutcome::Interrupted)
    );
}

fn assert_full_capacity(engine: &EngineTask, parent: &ThreadId) {
    let ledger = engine.ledger(parent);
    let slots = capacity(
        &ledger,
        engine.delegation.roots.values(),
        TurnId(Seq(9)),
        Harness::Codex,
    );
    assert_eq!(slots.root, LIMITS.per_root);
    assert_eq!(slots.harness, LIMITS.per_harness);
    assert_eq!(slots.cohort, LIMITS.per_cohort);
    assert_eq!(slots.app, LIMITS.app_wide);
}

fn take_events(events: &mut EngineEvents) -> Vec<EngineEvent> {
    std::iter::from_fn(|| events.try_recv()).collect()
}

async fn assert_memory_matches_store(engine: &EngineTask) {
    let stored = engine.store.delegation_ledgers().await.unwrap();
    assert_eq!(engine.delegation.roots.len(), stored.len());
    for (root, row) in stored {
        let SavedDelegationLedger::Available(ledger) = row else {
            panic!("the test only seeds readable ledger rows");
        };
        assert_eq!(
            serde_json::to_value(&engine.delegation.roots[&root]).unwrap(),
            serde_json::to_value(ledger).unwrap(),
            "{root}",
        );
    }
}

fn engine(
    path: &Path,
    discovery: Option<DiscoveryEnvironment>,
) -> (
    EngineTask,
    EngineEvents,
    Arc<AtomicUsize>,
    Option<crate::thread_store::StorageThread>,
) {
    let (sender, events) = channel();
    let (store, saved, worker) =
        ThreadStore::start(StorageConfig::Disk(path.to_owned()), sender.clone()).unwrap();
    let opens = Arc::new(AtomicUsize::new(0));
    let mut config = EngineConfig::default().drivers;
    config.test_session_opens = Some(opens.clone());
    let (_, commands) = mpsc::unbounded_channel();
    let task = EngineTask::new(
        config,
        discovery,
        (store, saved),
        (commands, TurnStops::default()),
        sender,
        None,
    );
    (task, events, opens, worker)
}

fn seed(path: &Path, id: &str, claimed: bool) -> ThreadId {
    let mut store = Store::open(path).unwrap();
    let parent = ThreadId::new(id);
    let mut root = record(parent.clone(), None);
    root.working_directory = path
        .parent()
        .map(|folder| folder.to_string_lossy().into_owned());
    store
        .create_thread_with_entries(
            &root,
            &[
                ThreadLogEntry {
                    seq: Seq::FIRST,
                    time_ms: 1,
                    event: ThreadEvent::UserMessage {
                        text: "Review".into(),
                    },
                },
                ThreadLogEntry {
                    seq: Seq(2),
                    time_ms: 1,
                    event: ThreadEvent::TurnEnd {
                        failure: None,
                        stop_origin: None,
                        reason: StopReason::Completed,
                        detail: None,
                    },
                },
            ],
        )
        .unwrap();
    let child = ThreadId::new(format!("{id}-child"));
    let delegation = DelegationId(id.into());
    let selection = DelegationSelection {
        harness: Harness::Codex,
        model: "prepared".into(),
    };
    let mut ledger = DelegationLedger {
        requests: vec![DelegationReceipt {
            turn: TURN,
            assignment: Some(DelegationAssignment {
                request: avcode_events::DelegationRequest {
                    turn: TURN,
                    cohort: TURN,
                    ..Default::default()
                },
                child_turn: Some(TURN),
                status: DelegationStatus {
                    id: delegation.clone(),
                    child: Some(child.clone()),
                    selection: selection.clone(),
                    state: DelegationState::Running,
                    ..Default::default()
                },
                ..Default::default()
            }),
            ..Default::default()
        }],
        cohorts: vec![DelegationCohort {
            turn: TURN,
            ..Default::default()
        }],
        wakes: Vec::new(),
    };
    if claimed {
        ledger.wakes.push(DelegationWake {
            id: avcode_events::WakeId("claimed".into()),
            cohort: TurnId(Seq(2)),
            turn: Some(TurnId(Seq(3))),
            state: WakeState::Claimed,
            ..Default::default()
        });
    }
    let mut update = write(ledger);
    update.child = Some((
        record(child, Some(parent.clone())),
        vec![ThreadLogEntry {
            seq: TURN.0,
            time_ms: 1,
            event: ThreadEvent::EngineMessage {
                text: "Assignment".into(),
                source: avcode_events::EngineMessageSource::DelegatedAssignment {
                    parent: parent.clone(),
                    delegation,
                    selection,
                },
            },
        }],
    ));
    store.write_delegation(&parent, &[], &update).unwrap();
    parent
}

fn record(id: ThreadId, parent: Option<ThreadId>) -> ThreadRecord {
    ThreadRecord {
        info: ThreadInfo {
            id,
            parent,
            driver: DriverSpec::Claude,
        },
        harness_session_id: None,
        title: "Prepared thread".into(),
        model: None,
        working_directory: None,
        permission_mode: PermissionMode::AutoReview,
        created_at_ms: 1,
        updated_at_ms: 1,
        projection: Default::default(),
    }
}
