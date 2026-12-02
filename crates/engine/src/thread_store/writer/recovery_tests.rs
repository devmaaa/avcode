//! Compares restart repairs from control facts with the legacy suffix fold.

use avcode_events::{
    Seq, StopReason, ThreadEvent, ThreadId, ThreadLogEntry, ToolCall, ToolCallId, ToolCallUpdate,
    ToolKind, ToolStatus,
};
use avcode_storage::{Store, ThreadRecord};
use rusqlite::Connection;

use crate::harness_process::ProcessJournal;
use crate::stress_data::{CLOCK, SEED, Session};

use super::recovery::recover_thread;

#[test]
fn generated_restart_preserves_the_repair_sequence() {
    let fresh = tempfile::tempdir().unwrap();
    let old = tempfile::tempdir().unwrap();
    let id = ThreadId::new("restart");
    let versions = [
        (fresh.path().join("threads"), false),
        (old.path().join("threads"), true),
    ];
    let mut repairs = Vec::new();
    for (path, legacy) in versions {
        let mut store = Store::open(&path).unwrap();
        let record = ThreadRecord {
            info: avcode_events::ThreadInfo {
                id: id.clone(),
                parent: None,
                driver: avcode_events::DriverSpec::Scripted {
                    script: "tour".into(),
                },
            },
            harness_session_id: None,
            title: "Generated restart".into(),
            model: None,
            working_directory: None,
            permission_mode: Default::default(),
            created_at_ms: CLOCK,
            updated_at_ms: CLOCK,
            projection: Default::default(),
        };
        store.create_thread(&record).unwrap();
        if legacy {
            Connection::open(&path)
                .unwrap()
                .execute("UPDATE threads SET control_version = 0", [])
                .unwrap();
        }
        let mut entries: Vec<_> = Session {
            len: 5_000,
            seed: SEED,
            tool_originals: false,
        }
        .entries()
        .take(2_670)
        .collect();
        let mut add = |event| {
            entries.push(ThreadLogEntry {
                seq: Seq(entries.len() as u64 + 1),
                time_ms: CLOCK,
                event,
            });
        };
        let id_for = |index| ToolCallId::new(format!("background-{index}"));
        add(ThreadEvent::ToolCallUpdate(
            ToolCallUpdate::new(id_for(1)).status(ToolStatus::Background),
        ));
        add(ThreadEvent::ToolCall(ToolCall::new(
            id_for(2),
            "Read",
            ToolKind::Read,
        )));
        add(ThreadEvent::ToolCallUpdate(
            ToolCallUpdate::new(id_for(2)).status(ToolStatus::Background),
        ));
        add(ThreadEvent::ToolCallUpdate(
            ToolCallUpdate::new(id_for(3)).status(ToolStatus::Background),
        ));
        for batch in entries.chunks(64) {
            store
                .append_batch(&batch.iter().map(|entry| (&id, entry)).collect::<Vec<_>>())
                .unwrap();
        }
        let projection = store.thread(&id).unwrap().unwrap().projection;
        let journal = ProcessJournal::open(&path);
        let mut repair = recover_thread(&store, &id, projection, &journal, None).unwrap();
        assert!(matches!(
            repair.last().unwrap().event,
            ThreadEvent::TurnEnd {
                reason: StopReason::Interrupted,
                ..
            }
        ));
        for entry in &mut repair {
            entry.time_ms = 0;
        }
        repairs.push(repair);
    }
    assert_eq!(repairs[0], repairs[1]);
}

#[test]
#[ignore = "compares startup repair on a private copy of a prepared store"]
#[expect(clippy::print_stdout, reason = "prints the compared repair counts")]
fn prepared_restart_matches_legacy_recovery() {
    let original = std::env::var_os("AVCODE_ADR0017_PREPARED").unwrap();
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("threads.sqlite");
    std::fs::copy(original, &path).unwrap();
    let mut store = Store::open(&path).unwrap();
    let records = store.list_threads().unwrap();
    let journal = ProcessJournal::open(&path);
    let mut repairs = 0;
    for (index, record) in records.iter().enumerate() {
        let id = &record.info.id;
        let projection = record.projection.clone();
        let previous = recover_thread(&store, id, projection.clone(), &journal, None).unwrap();
        store.prepare_control(id).unwrap();
        let ready = recover_thread(&store, id, projection, &journal, None).unwrap();
        assert!(
            previous
                .iter()
                .map(|entry| (&entry.event, entry.seq))
                .eq(ready.iter().map(|entry| (&entry.event, entry.seq))),
            "repair difference, prepared thread {index}, {} vs {} entries",
            previous.len(),
            ready.len()
        );
        repairs += ready.len();
    }
    println!(
        "prepared repair parity, {} threads, {repairs} repairs",
        records.len()
    );
}
