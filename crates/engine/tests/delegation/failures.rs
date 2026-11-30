use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use avcode_engine::{LogError, LogStore, MemoryLog, ThreadLog};
use avcode_events::{DelegationErrorCode, EngineMessageSource, Seq};
use tokio::sync::oneshot;

use super::*;

#[derive(Debug, Default)]
struct Faults {
    fail_launch: AtomicBool,
    fail_settlement: AtomicBool,
    settlement_failed: Mutex<Option<oneshot::Sender<()>>>,
}

#[derive(Debug)]
struct FaultStore(Arc<Faults>);

impl LogStore for FaultStore {
    fn open(&self, _: &ThreadId) -> Result<Box<dyn ThreadLog>, LogError> {
        Ok(Box::new(FaultLog {
            log: MemoryLog::default(),
            faults: self.0.clone(),
        }))
    }
}

#[derive(Debug)]
struct FaultLog {
    log: MemoryLog,
    faults: Arc<Faults>,
}

impl ThreadLog for FaultLog {
    fn last_seq(&self) -> Option<Seq> {
        self.log.last_seq()
    }

    fn append(&mut self, entry: &ThreadLogEntry) -> Result<(), LogError> {
        self.append_batch(std::slice::from_ref(entry))
    }

    fn append_batch(&mut self, entries: &[ThreadLogEntry]) -> Result<(), LogError> {
        if entries.iter().any(|entry| {
            matches!(
                entry.event,
                ThreadEvent::EngineMessage {
                    source: EngineMessageSource::DelegatedAssignment { .. },
                    ..
                }
            )
        }) && self.faults.fail_launch.swap(false, Ordering::SeqCst)
        {
            return Err(LogError::new("Injected assignment write failure"));
        }
        if entries.iter().any(|entry| {
            matches!(
                entry.event,
                ThreadEvent::DelegationChanged {
                    state: DelegationState::Settled { .. },
                    ..
                }
            )
        }) && self.faults.fail_settlement.swap(false, Ordering::SeqCst)
        {
            if let Some(notify) = self.faults.settlement_failed.lock().unwrap().take() {
                let _ = notify.send(());
            }
            return Err(LogError::new("Injected settlement write failure"));
        }
        self.log.append_batch(entries)
    }

    fn read_after(&self, after: Option<Seq>) -> Result<Vec<ThreadLogEntry>, LogError> {
        self.log.read_after(after)
    }
}

#[tokio::test]
async fn failed_assignment_write_leaves_no_child_and_retries_return_the_saved_error() {
    let faults = Faults {
        fail_launch: AtomicBool::new(true),
        ..Faults::default()
    };
    let request = request("child", Harness::Antigravity);
    let script = report(launch(Script::new(), "first", request.clone()), "first");
    let script = report(launch(script, "retry", request), "retry");
    let mut app = App::start(
        EngineConfig::default()
            .log_store(Arc::new(FaultStore(Arc::new(faults))))
            .script("parent", script),
    );
    let root = app.root("parent", PermissionMode::FullAccess).await;
    let first = app.reply(&root, "first").await.unwrap_err();
    assert_eq!(first.code, DelegationErrorCode::StorageUnavailable);
    assert_eq!(first, app.reply(&root, "retry").await.unwrap_err());
    assert_eq!(app.summaries().await.len(), 1);
    let log = app.replay(&root).await;
    assert_eq!(
        log.iter()
            .filter(|entry| matches!(&entry.event,
                ThreadEvent::DelegationChanged { state: DelegationState::Rejected { error }, .. }
                    if error.refusal == Some(avcode_events::DelegationRefusal::StorageUnavailable)
            ))
            .count(),
        1
    );
    assert!(
        !log.iter()
            .any(|entry| matches!(entry.event, ThreadEvent::DelegatedThreadLinked(_)))
    );
}

#[tokio::test]
async fn recovering_a_refused_launch_does_not_record_the_refusal_again() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.sqlite");
    let config = || {
        EngineConfig::default()
            .database_path(&path)
            .script("parent", solo())
    };
    let mut app = App::start(config());
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER refuse_child BEFORE INSERT ON threads
         WHEN NEW.parent_id IS NOT NULL
         BEGIN SELECT RAISE(ABORT, 'child write refused'); END;",
        )
        .unwrap();
    let root = app.root("parent", PermissionMode::FullAccess).await;
    assert_eq!(
        app.reply(&root, "child").await.unwrap_err().code,
        DelegationErrorCode::StorageUnavailable
    );
    app.end(&root, StopReason::Completed).await;
    app.engine.shutdown();

    let mut app = App::start(config());
    let refusals: Vec<_> = app
        .replay(&root)
        .await
        .into_iter()
        .filter_map(|entry| match entry.event {
            ThreadEvent::DelegationChanged {
                state: DelegationState::Rejected { error },
                ..
            } => error.refusal,
            _ => None,
        })
        .collect();
    assert_eq!(
        refusals,
        [avcode_events::DelegationRefusal::StorageUnavailable]
    );
}

#[tokio::test]
async fn a_failed_settlement_leaves_the_saved_state_and_blocks_further_delegation_on_its_root() {
    let (notify, settlement_failed) = oneshot::channel();
    let faults = Faults {
        fail_settlement: AtomicBool::new(true),
        settlement_failed: Mutex::new(Some(notify)),
        ..Faults::default()
    };
    let mut app = App::start(
        EngineConfig::default()
            .log_store(Arc::new(FaultStore(Arc::new(faults))))
            .script("parent", solo()),
    );
    let root = app.root("parent", PermissionMode::FullAccess).await;
    let link = app.link(&root).await;
    let permission = app.permission(&link.child, "log-repair").await;
    app.end(&root, StopReason::Completed).await;
    app.answer(&link.child, permission, "allow");
    tokio::time::timeout(Duration::from_secs(15), settlement_failed)
        .await
        .unwrap()
        .unwrap();
    let request = app.request();
    let _ = app.engine.send(Command::DeliverDelegationResults {
        parent: root.clone(),
        request: Some(request),
    });
    app.find(|event| match event {
        EngineEvent::CommandRejected {
            request: Some(actual),
            kind: avcode_events::RejectionKind::Storage,
            ..
        } if *actual == request => Some(()),
        _ => None,
    })
    .await;
    let summaries = app.summaries().await;
    let parent = summaries.iter().find(|row| row.info.id == root).unwrap();
    assert_eq!(parent.delegations.unwrap().unfinished, 1);
    assert!(!app.replay(&root).await.iter().any(|entry| matches!(
        entry.event,
        ThreadEvent::DelegationChanged {
            state: DelegationState::Settled { .. },
            ..
        }
    )));
}
