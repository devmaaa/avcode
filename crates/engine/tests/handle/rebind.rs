use rusqlite::Connection;

use super::*;

#[tokio::test]
async fn folder_rebind_survives_restart_and_resets_the_session() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("threads.sqlite");
    let folder = |name| directory.path().join(name).to_str().unwrap().to_owned();
    for name in ["old", "new"] {
        std::fs::create_dir(folder(name)).unwrap();
    }
    let config = || EngineConfig::default().database_path(&file);
    let (engine, mut events) = start(config()).unwrap();
    let mut command = start_command(1, None, MARKDOWN_TOUR, None);
    if let Command::StartThread {
        working_directory, ..
    } = &mut command
    {
        *working_directory = Some(folder("old"));
    }
    engine.send(command).unwrap();
    let root = started(&mut events).await;
    let child = start_child(&engine, &mut events, &root, 2).await;
    let db = Connection::open(&file).unwrap();
    db.execute(
        "UPDATE threads SET harness_session_id='old-session' WHERE id=?1",
        [&root.0],
    )
    .unwrap();
    rebind(&engine, &root, folder("missing"), 3);
    rejected(&mut events, 3, RejectionKind::WorkingFolderUnusable).await;
    rebind(&engine, &root, folder("new"), 4);
    changed(&mut events, &root, |row| {
        row.working_directory == Some(folder("new"))
    })
    .await;
    let later = start_child(&engine, &mut events, &root, 5).await;
    drop(engine);

    let (engine, mut events) = start(config()).unwrap();
    let summaries = list(&engine, &mut events, true).await;
    for (id, name) in [(&root, "new"), (&child, "old"), (&later, "new")] {
        let summary = summaries.iter().find(|row| &row.info.id == id).unwrap();
        assert_eq!(summary.working_directory, Some(folder(name)));
    }
    let saved: Option<String> = db
        .query_row(
            "SELECT harness_session_id FROM threads WHERE id=?1",
            [&root.0],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(saved, None);
    let entries = replay(&engine, &mut events, &root).await;
    assert!(
        matches!(&entries[1].event, ThreadEvent::WorkingFolderRebound { working_directory } if *working_directory == folder("new"))
    );
    assert_eq!(entries[2].event, ThreadEvent::HarnessSessionReset);
}

#[tokio::test]
async fn folder_rebind_rejects_a_running_descendant() {
    let directory = tempfile::tempdir().unwrap();
    let (engine, mut events) =
        start(EngineConfig::default().script("waiting", waiting_script())).unwrap();
    engine
        .send(start_command(1, None, MARKDOWN_TOUR, None))
        .unwrap();
    let root = started(&mut events).await;
    engine
        .send(start_command(
            2,
            Some(root.clone()),
            "waiting",
            Some("Work"),
        ))
        .unwrap();
    let child = started(&mut events).await;
    changed(&mut events, &child, |row| {
        row.activity == ThreadActivity::WaitingForPermission
    })
    .await;
    rebind(
        &engine,
        &root,
        directory.path().to_str().unwrap().to_owned(),
        3,
    );
    rejected(&mut events, 3, RejectionKind::SubtreeTurnRunning).await;
    assert_eq!(replay(&engine, &mut events, &root).await.len(), 1);
}

async fn start_child(
    engine: &Engine,
    events: &mut EngineEvents,
    parent: &ThreadId,
    request: u64,
) -> ThreadId {
    engine
        .send(start_command(
            request,
            Some(parent.clone()),
            MARKDOWN_TOUR,
            None,
        ))
        .unwrap();
    started(events).await
}

fn rebind(engine: &Engine, thread: &ThreadId, working_directory: String, request: u64) {
    engine
        .send(Command::RebindWorkingFolder {
            thread: thread.clone(),
            working_directory,
            request: Some(RequestId(request)),
        })
        .unwrap();
}
