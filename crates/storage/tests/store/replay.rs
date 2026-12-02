use super::*;

#[test]
fn reads_around_an_oversized_legacy_row_within_the_page_budget() {
    use avcode_events::ReplayPage;
    use avcode_storage::{MAX_REPLAY_ENTRY_BYTES, MAX_REPLAY_PAGE_BYTES};

    let dir = tempdir().unwrap();
    let path = dir.path().join("threads.db");
    let mut store = Store::open(&path).unwrap();
    let record = thread_record("paged");
    let id = &record.info.id;
    store.create_thread(&record).unwrap();
    let raw = Connection::open(&path).unwrap();
    let entries: Vec<_> = (1..=12)
        .map(|seq| ThreadLogEntry {
            seq: Seq(seq),
            time_ms: seq,
            event: ThreadEvent::MessageChunk {
                text: if seq == 12 {
                    "x".repeat(300_000)
                } else {
                    "\n🦀".repeat(36_000)
                },
            },
        })
        .collect();
    for entry in &entries {
        raw.execute(
            "INSERT INTO thread_log (thread_id, seq, time_ms, event_json) VALUES (?1,?2,?2,?3)",
            params![
                id.as_str(),
                entry.seq.0 as i64,
                serde_json::to_string(&entry.event).unwrap()
            ],
        )
        .unwrap();
    }
    let mut sequences = Vec::new();
    let mut before = None;
    loop {
        let page = store
            .read_page(
                id,
                Some(Seq(2)),
                ReplayPage {
                    before,
                    limit: 512,
                    forward: false,
                },
            )
            .unwrap();
        assert!(serde_json::to_vec(&page).unwrap().len() as u64 <= MAX_REPLAY_PAGE_BYTES);
        assert!(page.gaps.is_empty());
        if before.is_none() {
            assert!(matches!(page.entries.last().unwrap().event,
                ThreadEvent::LogEntryTooLarge { original_bytes } if original_bytes > MAX_REPLAY_ENTRY_BYTES));
            assert!(page.older_before.is_some());
        }
        sequences.extend(page.entries.iter().rev().map(|entry| entry.seq.0));
        before = page.older_before;
        if before.is_none() {
            break;
        }
    }
    assert_eq!(sequences, (3..=12).rev().collect::<Vec<_>>());
    assert_eq!(store.read_after(id, Some(Seq(11))).unwrap(), entries[11..]);
}

#[test]
fn an_engine_message_opens_a_turn_in_a_partial_page() {
    use avcode_events::{EngineMessageSource, ReplayPage};

    let dir = tempdir().unwrap();
    let mut store = Store::open(dir.path().join("threads.db")).unwrap();
    let record = thread_record("paged");
    let id = &record.info.id;
    store.create_thread(&record).unwrap();
    store
        .append(
            id,
            &ThreadLogEntry {
                seq: Seq(1),
                time_ms: 1,
                event: ThreadEvent::EngineMessage {
                    source: EngineMessageSource::Unknown,
                    text: "A delegation result".into(),
                },
            },
        )
        .unwrap();
    store.append(id, &entry(2)).unwrap();
    let range = ReplayPage {
        before: None,
        limit: 1,
        forward: false,
    };
    let page = store.read_page(id, None, range).unwrap();
    assert_eq!(page.entries, [entry(2)]);
    assert_eq!(page.older_before, Some(Seq(2)));
    assert_eq!(page.turn_started_before, Some(Seq(1)));
    assert_eq!(page.turn_open_after, Some(Seq(1)));
    let empty = store.read_page(id, Some(Seq(3)), range).unwrap();
    assert!(empty.entries.is_empty());
    assert!(empty.turn_started_before.is_none());
    assert!(empty.turn_open_after.is_none());
}

#[test]
fn legacy_replay_bounds_tool_payload_without_rewriting_the_row() {
    use avcode_events::{ToolCall, ToolCallContent, ToolCallId, ToolKind};

    let dir = tempdir().unwrap();
    let path = dir.path().join("threads.db");
    let mut store = Store::open(&path).unwrap();
    let record = thread_record("legacy");
    let id = &record.info.id;
    store.create_thread(&record).unwrap();
    let mut call = ToolCall::new(ToolCallId::new("tool"), "Read", ToolKind::Read);
    call.content = vec![ToolCallContent::Text {
        text: "🦀".repeat(20_000),
    }];
    let json = serde_json::to_string(&ThreadEvent::ToolCall(call)).unwrap();
    let raw = Connection::open(&path).unwrap();
    raw.execute(
        "INSERT INTO thread_log (thread_id, seq, time_ms, event_json) VALUES (?1,1,1,?2)",
        params![id.as_str(), json],
    )
    .unwrap();

    let entries = store.read_after(id, None).unwrap();
    let ThreadEvent::ToolCall(call) = &entries[0].event else {
        panic!("expected a tool call")
    };
    assert!(
        matches!(call.content.as_slice(), [ToolCallContent::Truncated { original_bytes, .. }]
        if *original_bytes >= 80_000)
    );
    let saved: String = raw
        .query_row("SELECT event_json FROM thread_log", [], |row| row.get(0))
        .unwrap();
    assert_eq!(saved, json);
}

#[test]
fn a_page_bounds_legacy_decoding_even_when_the_tool_results_shrink() {
    use avcode_events::{ReplayPage, ToolCall, ToolCallContent, ToolCallId};
    use avcode_storage::{MAX_REPLAY_ENTRY_BYTES, MAX_REPLAY_PAGE_BYTES};

    let dir = tempdir().unwrap();
    let path = dir.path().join("threads.db");
    let mut store = Store::open(&path).unwrap();
    let record = thread_record("legacy");
    let thread = &record.info.id;
    store.create_thread(&record).unwrap();
    let mut call = ToolCall::new(ToolCallId::new("tool"), "Read", ToolKind::Read);
    call.content = vec![ToolCallContent::Text {
        text: "x".repeat(220_000),
    }];
    let json = serde_json::to_string(&ThreadEvent::ToolCall(call)).unwrap();
    assert!((json.len() as u64) < MAX_REPLAY_ENTRY_BYTES);
    let raw = Connection::open(&path).unwrap();
    raw.execute(
        "WITH RECURSIVE seqs(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM seqs WHERE n < 8)
         INSERT INTO thread_log (thread_id, seq, time_ms, event_json) SELECT ?1,n,n,?2 FROM seqs",
        params![thread.as_str(), json],
    )
    .unwrap();
    let range = ReplayPage {
        before: None,
        limit: 512,
        forward: false,
    };
    let page = store.read_page(thread, None, range).unwrap();
    assert_eq!(
        page.entries.len() as u64,
        MAX_REPLAY_PAGE_BYTES / json.len() as u64
    );
    assert_eq!(page.older_before, Some(Seq(5)));
    // An append while the app holds the cursor belongs only to its live tail.
    store.append(thread, &entry(9)).unwrap();
    let older = store
        .read_page(
            thread,
            None,
            ReplayPage {
                before: page.older_before,
                ..range
            },
        )
        .unwrap();
    assert_eq!(
        older.entries.last().unwrap().seq.next(),
        page.entries[0].seq
    );
    assert_eq!(older.older_before, None);
    assert!(older.gaps.is_empty());
}

#[test]
fn forward_pages_seek_from_a_sequence_and_keep_their_actual_turn_edges() {
    use avcode_events::{ReplayPage, StopReason};

    let dir = tempdir().unwrap();
    let mut store = Store::open(dir.path().join("threads.db")).unwrap();
    let record = thread_record("forward");
    let id = &record.info.id;
    store.create_thread(&record).unwrap();

    let mut entries: Vec<_> = (1..=9).map(entry).collect();
    entries[0].event = ThreadEvent::UserMessage {
        text: "Start".into(),
    };
    entries[4].event = ThreadEvent::TurnEnd {
        reason: StopReason::Completed,
        detail: None,
        failure: None,
        stop_origin: None,
    };
    for entry in &entries {
        store.append(id, entry).unwrap();
    }

    let forward = ReplayPage {
        before: Some(Seq(8)),
        limit: 2,
        forward: true,
    };
    let first = store.read_page(id, Some(Seq(2)), forward).unwrap();
    assert_eq!(first.entries, entries[2..4]);
    assert_eq!(first.turn_started_before, Some(Seq(1)));
    assert_eq!(first.turn_open_after, Some(Seq(1)));
    assert!(first.gaps.is_empty());

    let second = store.read_page(id, Some(Seq(4)), forward).unwrap();
    assert_eq!(second.entries, entries[4..6]);
    assert_eq!(second.turn_started_before, Some(Seq(1)));
    assert_eq!(second.turn_open_after, None);
    assert!(second.gaps.is_empty());

    let last = store.read_page(id, Some(Seq(6)), forward).unwrap();
    assert_eq!(last.entries, entries[6..7]);
    assert_eq!(last.turn_started_before, None);
    assert!(last.gaps.is_empty());

    for (after, disk) in [(2, first), (4, second), (6, last)] {
        assert_eq!(
            disk,
            avcode_storage::page_from_entries(&entries, Some(Seq(after)), forward)
        );
    }
}
