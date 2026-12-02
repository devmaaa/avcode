use avcode_events::{
    DriverSpec, EngineEvent, PermissionMode, PermissionModeCause, Seq, ThreadEvent, ThreadId,
    ThreadInfo, ThreadLogEntry,
};
use avcode_storage::ThreadRecord;
use tokio::sync::oneshot;

use super::*;

fn record(id: &ThreadId) -> ThreadRecord {
    ThreadRecord {
        info: ThreadInfo {
            id: id.clone(),
            parent: None,
            driver: DriverSpec::Scripted {
                script: "tour".into(),
            },
        },
        harness_session_id: None,
        title: avcode_storage::UNTITLED.into(),
        model: None,
        working_directory: None,
        permission_mode: Default::default(),
        created_at_ms: 1,
        updated_at_ms: 1,
        projection: Default::default(),
    }
}

fn work(id: ThreadId, seq: Seq) -> (Append, oneshot::Receiver<Result<(), LogError>>) {
    let (ack, reply) = oneshot::channel();
    let entries = vec![ThreadLogEntry {
        seq,
        time_ms: 1,
        event: ThreadEvent::MessageChunk {
            text: id.to_string(),
        },
    }];
    (
        Append {
            thread: id,
            entries,
            live: true,
            end: None,
            ack,
        },
        reply,
    )
}

#[test]
fn a_rejected_append_does_not_poison_another_threads_batch() {
    let directory = tempfile::tempdir().unwrap();
    let mut store = Store::open(directory.path().join("threads.sqlite")).unwrap();
    let invalid = ThreadId::new("invalid");
    let healthy = ThreadId::new("healthy");
    for id in [&invalid, &healthy] {
        store.create_thread(&record(id)).unwrap();
    }
    let (events, mut published) = crate::event_delivery::channel();
    let mut backend = Backend::new(Tables::Disk(store), events);
    let (bad, mut bad_reply) = work(invalid.clone(), Seq(2));
    let (good, mut good_reply) = work(healthy.clone(), Seq(1));

    commit(&mut backend, vec![bad, good]);

    assert!(bad_reply.try_recv().unwrap().is_err());
    assert!(good_reply.try_recv().unwrap().is_ok());
    assert!(backend.read_after(&invalid, None).unwrap().is_empty());
    let saved = backend.read_after(&healthy, None).unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(
        published.try_recv().unwrap(),
        EngineEvent::Thread {
            thread: healthy,
            entry: saved[0].clone(),
        }
    );
    assert!(published.try_recv().is_none());
}

#[test]
fn mode_changes_check_only_the_subtree_and_update_an_unopened_child() {
    let directory = tempfile::tempdir().unwrap();
    let mut store = Store::open(directory.path().join("threads.sqlite")).unwrap();
    let root = ThreadId::new("root");
    let child = ThreadId::new("child");
    let unrelated = ThreadId::new("unrelated");
    store.create_thread(&record(&root)).unwrap();
    let mut child_record = record(&child);
    child_record.info.parent = Some(root.clone());
    store.create_thread(&child_record).unwrap();
    store.create_thread(&record(&unrelated)).unwrap();
    let (events, mut published) = crate::event_delivery::channel();
    let mut backend = Backend::new(Tables::Disk(store), events);
    let (mut work, mut reply) = work(root.clone(), Seq::FIRST);
    work.entries[0].event = ThreadEvent::PermissionModeChanged {
        requested: PermissionMode::ReadOnly,
        effective: PermissionMode::ReadOnly,
        cause: PermissionModeCause::Person,
    };

    let before = backend
        .before_append(work.entries.iter().map(|entry| (&root, entry)))
        .unwrap();
    assert_eq!(before.len(), 2);
    assert!(before.contains_key(&root) && before.contains_key(&child));
    commit(&mut backend, vec![work]);
    assert!(reply.try_recv().unwrap().is_ok());
    let updates: std::collections::HashSet<_> = std::iter::from_fn(|| published.try_recv())
        .filter_map(|event| match event {
            EngineEvent::ThreadSummaryChanged { summary } => {
                assert_eq!(summary.permission_mode, PermissionMode::ReadOnly);
                Some(summary.info.id)
            }
            _ => None,
        })
        .collect();
    assert_eq!(updates, [root, child].into());
}

#[test]
fn disk_append_publishes_the_committed_preview_without_rebuilding_it() {
    use super::super::updates::PREVIEW_REBUILDS;
    use avcode_events::{ToolCall, ToolCallId, ToolKind};

    let directory = tempfile::tempdir().unwrap();
    let mut store = Store::open(directory.path().join("threads.sqlite")).unwrap();
    let id = ThreadId::new("preview");
    store.create_thread(&record(&id)).unwrap();
    let (events, mut published) = crate::event_delivery::channel();
    let mut backend = Backend::new(Tables::Disk(store), events);
    let (mut input, mut reply) = work(id, Seq::FIRST);
    let mut tool = ToolCall::new(ToolCallId::new("edit"), "Edit", ToolKind::Edit);
    tool.raw_input = Some("x".repeat(80_000));
    input.entries[0].event = ThreadEvent::ToolCall(tool);
    PREVIEW_REBUILDS.with(|count| count.set(0));

    commit(&mut backend, vec![input]);

    assert!(reply.try_recv().unwrap().is_ok());
    assert!(
        matches!(published.try_recv(), Some(EngineEvent::Thread { entry, .. })
        if matches!(&entry.event, ThreadEvent::ToolCall(call) if call.payload.raw_input_at == Some(Seq::FIRST)))
    );
    assert_eq!(PREVIEW_REBUILDS.with(std::cell::Cell::get), 0);
}
