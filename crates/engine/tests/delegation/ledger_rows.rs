use avcode_events::{
    DelegationErrorCode, DelegationId, PermissionModeCause, RejectionKind, Seq, ThreadInfo,
};
use avcode_storage::{Store, ThreadRecord};
use rusqlite::{Connection, params};

use super::*;

#[tokio::test]
async fn unreadable_and_newer_ledgers_leave_other_roots_available() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.sqlite");
    let rows = [
        (ThreadId::new("a-corrupt"), " {\"requests\": "),
        (
            ThreadId::new("b-newer"),
            r#"{"schema_version":99,"requests":[],"cohorts":[],"wakes":[],"future":true}"#,
        ),
        (
            ThreadId::new("c-good"),
            r#"{"requests":[],"cohorts":[],"wakes":[]}"#,
        ),
    ];
    let mut store = Store::open(&path).unwrap();
    for (id, _) in &rows {
        store
            .create_thread_with_entry(
                &root_record(id.clone()),
                &ThreadLogEntry {
                    seq: Seq::FIRST,
                    time_ms: 1,
                    event: ThreadEvent::PermissionModeChanged {
                        requested: PermissionMode::FullAccess,
                        effective: PermissionMode::FullAccess,
                        cause: PermissionModeCause::Person,
                    },
                },
            )
            .unwrap();
    }
    drop(store);
    let connection = Connection::open(&path).unwrap();
    for (id, json) in &rows {
        connection
            .execute(
                "INSERT INTO delegation_ledgers (parent_id, ledger_json) VALUES (?1, ?2)",
                params![id.as_str(), json],
            )
            .unwrap();
    }
    drop(connection);

    let mut app = App::start(
        EngineConfig::default()
            .database_path(&path)
            .script("parent", solo()),
    );
    for (id, _) in &rows {
        let _ = app.engine.send(Command::SendPrompt {
            request: None,
            thread: id.clone(),
            text: "Review".into(),
        });
    }
    let [(corrupt, _), (newer, _), (good, _)] = &rows;
    assert_control_isolation(&mut app, [corrupt, newer], good).await;
    for id in [corrupt, newer] {
        assert_eq!(
            app.reply(id, "child").await.unwrap_err().code,
            DelegationErrorCode::StorageUnavailable
        );
        app.end(id, StopReason::Completed).await;
        let request = app.request();
        let _ = app.engine.send(Command::DeliverDelegationResults {
            parent: id.clone(),
            request: Some(request),
        });
        assert_storage_rejection(&mut app, request).await;
    }
    app.engine.shutdown();

    let connection = Connection::open(path).unwrap();
    for (id, original) in &rows[..2] {
        let saved: Vec<u8> = connection
            .query_row(
                "SELECT CAST(ledger_json AS BLOB) FROM delegation_ledgers WHERE parent_id = ?1",
                [id.as_str()],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(saved, original.as_bytes());
    }
}

async fn assert_control_isolation(app: &mut App, unavailable: [&ThreadId; 2], good: &ThreadId) {
    let assignment = delegated(app.reply(good, "child").await);
    let child = assignment.child.unwrap();
    app.permission(&child, "log-repair").await;
    for id in unavailable {
        let request = app.request();
        app.engine
            .send(Command::CancelDelegation {
                parent: id.clone(),
                delegation: DelegationId("unreadable".into()),
                request: Some(request),
            })
            .unwrap();
        assert_storage_rejection(app, request).await;
        let request = app.request();
        app.engine
            .send(Command::StopSubtree {
                root: id.clone(),
                request: Some(request),
            })
            .unwrap();
        assert_storage_rejection(app, request).await;
    }
    let request = app.request();
    app.engine
        .send(Command::CancelDelegation {
            parent: good.clone(),
            delegation: assignment.id,
            request: Some(request),
        })
        .unwrap();
    app.find(|event| match event {
        EngineEvent::DelegationCancelled {
            request: Some(actual),
            ..
        } if *actual == request => Some(()),
        _ => None,
    })
    .await;
    let request = app.request();
    app.engine
        .send(Command::StopSubtree {
            root: good.clone(),
            request: Some(request),
        })
        .unwrap();
    app.find(|event| match event {
        EngineEvent::SubtreeStopAccepted {
            request: Some(actual),
            affected,
            ..
        } if *actual == request => {
            assert!(affected.contains(&child));
            Some(())
        }
        _ => None,
    })
    .await;
}

async fn assert_storage_rejection(app: &mut App, request: RequestId) {
    let kind = app
        .find(|event| match event {
            EngineEvent::CommandRejected {
                request: Some(actual),
                kind,
                ..
            } if *actual == request => Some(*kind),
            _ => None,
        })
        .await;
    assert_eq!(kind, RejectionKind::Storage);
}

fn root_record(id: ThreadId) -> ThreadRecord {
    ThreadRecord {
        info: ThreadInfo {
            id,
            parent: None,
            driver: DriverSpec::Scripted {
                script: "parent".into(),
            },
        },
        harness_session_id: None,
        title: "Review".into(),
        model: None,
        working_directory: None,
        permission_mode: PermissionMode::FullAccess,
        created_at_ms: 1,
        updated_at_ms: 1,
        projection: Default::default(),
    }
}
