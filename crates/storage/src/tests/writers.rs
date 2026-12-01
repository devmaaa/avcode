use std::path::Path;
use std::sync::Barrier;
use std::thread;
use std::time::Duration;

use super::*;

#[test]
fn concurrent_connections_keep_logs_ordered_and_refuse_a_racing_repeat() {
    const WRITERS: usize = 4;
    const ENTRIES: u64 = 32;
    let dir = tempdir().unwrap();
    let path = dir.path().join("threads.db");
    let mut reader = open_writer(&path);
    let shared = thread_record("shared");
    reader.create_thread(&shared).unwrap();
    let records: Vec<_> = (0..WRITERS)
        .map(|n| thread_record(&n.to_string()))
        .collect();
    let stores: Vec<_> = (0..WRITERS).map(|_| open_writer(&path)).collect();
    let ready = Barrier::new(WRITERS);
    let raced = Barrier::new(WRITERS);
    let entries: Vec<_> = (1..=ENTRIES).map(entry).collect();
    for record in &records {
        reader.create_thread(record).unwrap();
    }
    let winners = thread::scope(|scope| {
        let handles: Vec<_> = records
            .iter()
            .zip(stores)
            .map(|(record, mut store)| {
                let shared_id = &shared.info.id;
                let ready = &ready;
                let raced = &raced;
                let entries = &entries;
                scope.spawn(move || {
                    ready.wait();
                    let first = store.append(shared_id, &entry(1));
                    // Finish the duplicate race before writing the independent logs.
                    raced.wait();
                    let won = match first {
                        Ok(()) => true,
                        Err(StorageError::SequenceMismatch {
                            expected: Seq(2),
                            actual: Seq(1),
                            ..
                        }) => false,
                        result => panic!(
                            "expected a duplicate sequence or a successful write, got {result:?}"
                        ),
                    };
                    let batch: Vec<_> = entries
                        .iter()
                        .map(|entry| (&record.info.id, entry))
                        .collect();
                    store.append_batch(&batch).unwrap();
                    won
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().unwrap())
            .filter(|&won| won)
            .count()
    });
    assert_eq!(winners, 1);
    assert_eq!(
        reader.read_after(&shared.info.id, None).unwrap(),
        vec![entry(1)]
    );
    for record in &records {
        assert_eq!(reader.read_after(&record.info.id, None).unwrap(), entries);
    }
}

fn open_writer(path: &Path) -> Store {
    let store = Store::open(path).unwrap();
    // These concurrent writers can contend with durable syncs from other tests.
    store
        .connection
        .busy_timeout(Duration::from_secs(30))
        .unwrap();
    store
}

fn entry(seq: u64) -> ThreadLogEntry {
    ThreadLogEntry {
        seq: Seq(seq),
        time_ms: seq + 10,
        event: ThreadEvent::MessageChunk {
            text: format!("Chunk {seq} of a streamed answer with a few words of markdown."),
        },
    }
}
