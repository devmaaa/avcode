//! Permission storage reads yield to ordinary writes even when retried.

use std::time::Duration;

use super::*;
use crate::thread_log::MemoryStore;

#[tokio::test]
async fn a_cancelled_page_cannot_queue_its_retry_ahead_of_a_write() {
    let (events, _reader) = crate::event_delivery::channel();
    let (store, _, _worker) =
        ThreadStore::start(StorageConfig::Memory(Arc::new(MemoryStore)), events).unwrap();
    let (entered, started) = oneshot::channel();
    let (release, blocked) = std::sync::mpsc::channel();
    let reading = store.clone();
    let first = tokio::spawn(async move {
        reading
            .read_for_permission(move |_| {
                entered.send(()).unwrap();
                blocked.recv().unwrap();
                Ok(())
            })
            .await
    });
    started.await.unwrap();
    first.abort();
    assert!(first.await.unwrap_err().is_cancelled());
    assert_eq!(store.permission_io.available_permits(), 0);

    let (order, mut observed) = mpsc::unbounded_channel();
    let (starting_retry, retry_started) = oneshot::channel();
    let retry_store = store.clone();
    let retry_order = order.clone();
    let retry = tokio::spawn(async move {
        starting_retry.send(()).unwrap();
        retry_store
            .read_for_permission(move |_| {
                retry_order.send("retry").unwrap();
                Ok(())
            })
            .await
    });
    retry_started.await.unwrap();
    let writing = store.clone();
    let write = tokio::spawn(async move {
        writing
            .ask(move |_| {
                order.send("write").unwrap();
                Ok(())
            })
            .await
    });

    tokio::time::timeout(Duration::from_secs(1), async {
        while store.sender.capacity() == QUEUE_CAPACITY {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(store.sender.capacity(), QUEUE_CAPACITY - 1);
    release.send(()).unwrap();
    write.await.unwrap().unwrap();
    retry.await.unwrap().unwrap();
    assert_eq!(observed.recv().await, Some("write"));
    assert_eq!(observed.recv().await, Some("retry"));
}

#[tokio::test]
async fn invalid_saved_input_cannot_be_issued_as_permission_evidence() {
    use avcode_events::{ThreadEvent, ToolCall, ToolCallId, ToolKind};
    use avcode_storage::Store;
    use rusqlite::Connection;

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.sqlite");
    let id = ThreadId::new("root");
    let mut storage = Store::open(&path).unwrap();
    let raw = Connection::open(&path).unwrap();
    raw.execute(
        r#"INSERT INTO threads (id, title, driver_json, created_at_ms, updated_at_ms)
           VALUES ('root', 'Review', '{"driver":"scripted","script":"tour"}', 1, 1)"#,
        [],
    )
    .unwrap();
    let mut call = ToolCall::new(ToolCallId::new("tool"), "Review", ToolKind::Execute);
    call.raw_input = Some("x".repeat(70_000));
    storage
        .append(
            &id,
            &ThreadLogEntry {
                seq: Seq::FIRST,
                time_ms: 1,
                event: ThreadEvent::ToolCall(call),
            },
        )
        .unwrap();
    drop(storage);

    let (events, _reader) = crate::event_delivery::channel();
    let (store, _, _worker) = ThreadStore::start(StorageConfig::Disk(path), events).unwrap();
    assert_eq!(
        store
            .read_permission_entries(id.clone(), vec![Seq::FIRST])
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        raw.execute(
            "UPDATE tool_payloads SET event_json = '{invalid', codec = 0, decoded_bytes = NULL",
            [],
        )
        .unwrap(),
        1
    );
    let error = store
        .read_permission_entries(id, vec![Seq::FIRST])
        .await
        .unwrap_err();
    assert_eq!(
        error.to_string(),
        "a permission evidence entry could not be verified"
    );
}
