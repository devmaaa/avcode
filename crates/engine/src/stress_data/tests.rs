use avcode_events::{Command, EngineEvent, ReplayPage, RequestId, Seq, ThreadEvent};
use avcode_storage::Store;

use super::*;

#[test]
fn generated_store_opens_at_both_edges_and_retains_originals() {
    let data = Data::new().unwrap();
    let session = Session {
        len: 1100,
        seed: SEED,
        tool_originals: true,
    };
    assert!(session.entries().eq(session.entries()));
    let growth = data.seed(&[session], true, true).unwrap();
    assert_eq!(growth.entries, 1100);
    assert_eq!(growth.checkpoint_wal_bytes, 0);
    assert_eq!(growth.largest_batch_events, BATCH);
    assert_eq!(growth.originals, 1);
    assert!(growth.original_bytes > 7 * 1024 * 1024);
    let store = Store::open(data.path()).unwrap();
    let id = Data::id(0);
    let last = store
        .read_page(
            &id,
            None,
            ReplayPage {
                before: None,
                limit: 128,
                forward: false,
            },
        )
        .unwrap();
    assert_eq!(last.entries.last().unwrap().seq, Seq(1100));
    assert_eq!(last.entries.len(), 128);
    let first = store
        .read_page(
            &id,
            None,
            ReplayPage {
                before: None,
                limit: 512,
                forward: true,
            },
        )
        .unwrap();
    assert_eq!(first.entries.first().unwrap().seq, Seq::FIRST);
    let gap = Seq((events::HOLE + 1) as u64);
    assert_eq!(first.gaps[0].first, gap);
    assert_eq!(first.gaps[0].last, gap);
    assert!(
        first
            .entries
            .iter()
            .any(|entry| matches!(entry.event, ThreadEvent::Unknown))
    );
}

#[tokio::test]
async fn generated_mixed_store_listing_leaves_unopened_threads_idle() {
    let data = Data::new().unwrap();
    let sessions = (0..16)
        .map(|index| Session {
            len: 64 + 31 * index,
            seed: SEED,
            tool_originals: false,
        })
        .collect::<Vec<_>>();
    let _ = data.seed(&sessions, false, false).unwrap();
    let (_engine, mut events) =
        crate::start(crate::EngineConfig::default().database_path(data.path())).unwrap();
    _engine
        .send(Command::ListThreads {
            request: RequestId(1),
            include_archived: true,
        })
        .unwrap();
    while let Some(event) = tokio::time::timeout(std::time::Duration::from_secs(4), events.recv())
        .await
        .unwrap()
    {
        if let EngineEvent::ThreadList { threads, .. } = event {
            assert_eq!(threads.len(), 16);
            assert!(threads.iter().all(|row| row.pending_permissions.is_empty()));
            return;
        }
    }
    panic!("thread list was never published");
}

#[test]
#[ignore = "seeds the three long-session SQLite sizes"]
fn stress_store_full() {
    use std::io::Write as _;
    use std::time::Instant;

    for len in [5_000, 50_000, 250_000] {
        let data = Data::new().unwrap();
        let session = Session {
            len,
            seed: SEED,
            tool_originals: true,
        };
        let started = Instant::now();
        let growth = data.seed(&[session], true, true).unwrap();
        let seed_ms = started.elapsed().as_secs_f64() * 1000.;
        let started = Instant::now();
        let store = Store::open(data.path()).unwrap();
        let reopen_ms = started.elapsed().as_secs_f64() * 1000.;
        let started = Instant::now();
        let page = store
            .read_page(
                &Data::id(0),
                None,
                ReplayPage {
                    before: None,
                    limit: 128,
                    forward: false,
                },
            )
            .unwrap();
        let page_ms = started.elapsed().as_secs_f64() * 1000.;
        assert_eq!(page.entries.last().unwrap().seq, Seq(len as u64));
        assert_eq!(page.entries.len(), 128);
        assert_eq!(growth.checkpoint_wal_bytes, 0);
        assert!(growth.largest_batch_events <= BATCH);
        writeln!(
            std::io::stdout().lock(),
            "{}",
            serde_json::json!({
                "case": "store", "growth": growth, "seed_ms": seed_ms,
                "reopen_ms": reopen_ms, "newest_page_ms": page_ms,
            })
        )
        .unwrap();
    }
}
