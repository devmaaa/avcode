use avcode_events::{DriverSpec, Seq, ThreadEvent, ThreadId, ThreadInfo, ThreadLogEntry};
use tempfile::tempdir;

use crate::{StorageError, Store, ThreadRecord};

mod delegation_ledger;
mod writers;

#[test]
fn a_full_database_does_not_advance_the_log_or_activity_time() {
    let dir = tempdir().unwrap();
    let mut store = Store::open(dir.path().join("threads.db")).unwrap();
    let thread = thread_record("thread");
    let id = &thread.info.id;
    store.create_thread(&thread).unwrap();
    let saved = store.thread(id).unwrap();
    let pages: i64 = store
        .connection
        .pragma_query_value(None, "page_count", |row| row.get(0))
        .unwrap();
    store
        .connection
        .pragma_update(None, "max_page_count", pages)
        .unwrap();
    let mut entry = ThreadLogEntry {
        seq: Seq(1),
        time_ms: 2,
        event: ThreadEvent::MessageChunk {
            text: "x".repeat(1024 * 1024),
        },
    };
    assert!(matches!(
        store.append(id, &entry),
        Err(StorageError::Full(_))
    ));
    assert_eq!(store.last_seq(id).unwrap(), None);
    assert_eq!(store.thread(id).unwrap(), saved);
    entry.event = ThreadEvent::MessageChunk {
        text: "small chunk".into(),
    };
    store.append(id, &entry).unwrap();
    assert_eq!(store.read_after(id, None).unwrap(), vec![entry]);
}

fn thread_record(id: &str) -> ThreadRecord {
    ThreadRecord {
        info: ThreadInfo {
            id: ThreadId::new(id),
            parent: None,
            driver: DriverSpec::Claude,
        },
        harness_session_id: None,
        title: "New thread".into(),
        model: None,
        working_directory: None,
        permission_mode: Default::default(),
        created_at_ms: 1,
        updated_at_ms: 1,
        projection: Default::default(),
    }
}
