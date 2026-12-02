//! Compares incremental control facts, backfill and recovery with full-read oracles.

use std::collections::{HashMap, HashSet};

use avcode_events::{
    PermissionId, PermissionOption, PermissionOptionKind, PermissionOutcome, PermissionResolver,
    Seq, ThreadEvent, ThreadId, ThreadLogEntry,
};
use avcode_storage::{Store, ThreadRecord};
use rusqlite::Connection;

use crate::harness_process::ProcessJournal;
use crate::permissions::grants::ThreadGrants;
use crate::thread_log::recording::native::Ownership;
use crate::thread_mode::{from_log, waiting_from_log};

use super::recovery::recover_thread;

mod generator;
use generator::{GRANTS, Rng, generate};

fn record(id: &ThreadId) -> ThreadRecord {
    ThreadRecord {
        info: avcode_events::ThreadInfo {
            id: id.clone(),
            parent: None,
            driver: avcode_events::DriverSpec::Scripted {
                script: "tour".into(),
            },
        },
        harness_session_id: None,
        title: "Probe".into(),
        model: None,
        working_directory: None,
        permission_mode: Default::default(),
        created_at_ms: 1,
        updated_at_ms: 1,
        projection: Default::default(),
    }
}

fn table(path: &std::path::Path, sql: &str) -> Vec<String> {
    let connection = Connection::open(path).unwrap();
    let mut statement = connection.prepare(sql).unwrap();
    let columns = statement.column_count();
    statement
        .query_map([], |row| {
            Ok((0..columns)
                .map(|index| format!("{:?}", row.get_ref(index).unwrap()))
                .collect::<Vec<_>>()
                .join("|"))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn facts(path: &std::path::Path) -> Vec<Vec<String>> {
    [
        "SELECT control_version, control_last_seq, control_json FROM threads",
        "SELECT grant, first_seq, first_live_seq FROM thread_grants ORDER BY grant",
        "SELECT request, grant, options FROM pending_thread_grants ORDER BY request",
        "SELECT session_scope, native_id, first_turn, has_gap, active_since FROM native_owners ORDER BY 1, 2",
        "SELECT native, scope, tool_id, first_seq, turn_order, background_order, restarted_in_turn, is_open, status FROM open_tools ORDER BY 1, 2, 3",
    ]
    .iter()
    .map(|sql| table(path, sql))
    .collect()
}

/// The pre-change live grant set: the log read at open, plus every later
/// person's choice whose first offered option with that id is "always".
fn old_live_grants(entries: &[ThreadLogEntry], open: usize) -> HashSet<String> {
    let historical = ThreadGrants::from_log(&entries[..open]);
    let mut set: HashSet<String> = GRANTS
        .iter()
        .filter(|grant| historical.contains(Some(grant)))
        .map(|grant| (*grant).to_owned())
        .collect();
    let mut pending: HashMap<&PermissionId, (&String, &Vec<PermissionOption>)> = HashMap::new();
    for entry in &entries[..open] {
        match &entry.event {
            ThreadEvent::PermissionRequest {
                id,
                options,
                grant: Some(grant),
                ..
            } => {
                pending.insert(id, (grant, options));
            }
            ThreadEvent::PermissionResolved { id, .. } => {
                pending.remove(id);
            }
            ThreadEvent::TurnEnd { .. } => pending.clear(),
            _ => {}
        }
    }
    for entry in &entries[open..] {
        match &entry.event {
            ThreadEvent::PermissionRequest {
                id,
                options,
                grant: Some(grant),
                ..
            } => {
                pending.insert(id, (grant, options));
            }
            ThreadEvent::PermissionResolved {
                id,
                outcome: PermissionOutcome::Selected { option },
                by: PermissionResolver::Person,
            } => {
                if let Some((grant, options)) = pending.remove(id)
                    && options
                        .iter()
                        .find(|offered| &offered.id == option)
                        .is_some_and(|offered| offered.kind == PermissionOptionKind::AllowAlways)
                {
                    set.insert(grant.clone());
                }
            }
            ThreadEvent::PermissionResolved { id, .. } => {
                pending.remove(id);
            }
            // The control fold discards waiting grants at every turn end,
            // including requests a live task might have retained.
            ThreadEvent::TurnEnd { .. } => pending.clear(),
            _ => {}
        }
    }
    set
}

struct Stores {
    _dir: tempfile::TempDir,
    paths: Vec<std::path::PathBuf>,
    stores: Vec<Store>,
}

const READY: usize = 0;
const LEGACY: usize = 1;
const MIDWAY: usize = 2;

fn stores(id: &ThreadId) -> Stores {
    let dir = tempfile::tempdir().unwrap();
    let mut paths = Vec::new();
    let mut stores = Vec::new();
    for (index, legacy) in [false, true, true].into_iter().enumerate() {
        let path = dir
            .path()
            .canonicalize()
            .unwrap()
            .join(format!("s{index}.sqlite"));
        let mut store = Store::open(&path).unwrap();
        store.disable_sync_for_fixture().unwrap();
        store.create_thread(&record(id)).unwrap();
        if legacy {
            Connection::open(&path)
                .unwrap()
                .execute("UPDATE threads SET control_version = 0", [])
                .unwrap();
        }
        paths.push(path);
        stores.push(store);
    }
    Stores {
        _dir: dir,
        paths,
        stores,
    }
}

fn strip(mut entries: Vec<ThreadLogEntry>) -> Vec<(Seq, ThreadEvent)> {
    entries
        .drain(..)
        .map(|entry| (entry.seq, entry.event))
        .collect()
}

#[derive(Default, Debug)]
struct Tally {
    seeds: usize,
    checkpoints: usize,
    repairs_compared: usize,
    repair_mismatch: Vec<String>,
    prepared_mismatch: Vec<String>,
    grant_oracle_mismatch: Vec<String>,
    live_grant_more: Vec<String>,
    live_grant_less: Vec<String>,
    owner_mismatch: Vec<String>,
    mode_mismatch: Vec<String>,
    ready_reads: Vec<String>,
    memory_mismatch: Vec<String>,
    legacy_rows: usize,
}

fn run_seed(seed: u64, len: usize, tally: &mut Tally) {
    let id = ThreadId::new("probe");
    let mut set = stores(&id);
    let events = generate(seed, len);
    let mut rng = Rng(seed ^ 0xABCD_EF01_2345_6789);
    let midway_at = 1 + rng.below(len as u64) as usize;
    let mut entries: Vec<ThreadLogEntry> = Vec::new();
    let mut seq = set.stores[READY]
        .last_seq(&id)
        .unwrap()
        .map_or(1, |seq| seq.0 + 1);
    let mut cursor = 0;
    let mut prepared_midway = false;
    let mut memory = avcode_storage::MemoryControl::default();
    for entry in set.stores[READY].read_after(&id, None).unwrap() {
        memory.observe(&entry);
    }
    while cursor < events.len() {
        let size = 1 + rng.below(20) as usize;
        let batch: Vec<ThreadLogEntry> = events[cursor..(cursor + size).min(events.len())]
            .iter()
            .map(|event| {
                let entry = ThreadLogEntry {
                    seq: Seq(seq),
                    time_ms: 10 + seq,
                    event: event.clone(),
                };
                seq += 1;
                entry
            })
            .collect();
        cursor += batch.len();
        for store in &mut set.stores {
            store
                .append_batch(&batch.iter().map(|entry| (&id, entry)).collect::<Vec<_>>())
                .unwrap();
        }
        for entry in &batch {
            memory.observe(entry);
        }
        entries.extend(batch);
        if !prepared_midway && cursor >= midway_at {
            set.stores[MIDWAY].prepare_control_slice(&id).unwrap();
            prepared_midway = true;
        }
        if rng.chance(30) || cursor == events.len() {
            tally.checkpoints += 1;
            check_point(seed, &id, &set, &entries, tally);
            check_memory(seed, &id, &set, &memory, tally);
        }
    }
    // Prepare the legacy store from scratch and compare all relations.
    set.stores[LEGACY].prepare_control(&id).unwrap();
    set.stores[MIDWAY].prepare_control(&id).unwrap();
    let ready = facts(&set.paths[READY]);
    for (name, path) in [
        ("legacy-prepared", &set.paths[LEGACY]),
        ("midway", &set.paths[MIDWAY]),
    ] {
        let other = facts(path);
        for (index, (left, right)) in ready.iter().zip(&other).enumerate() {
            if left != right {
                tally.prepared_mismatch.push(format!(
                    "seed {seed} {name} relation {index}: ready {left:?} vs {right:?}"
                ));
            }
        }
    }
    tally.seeds += 1;
}

fn check_point(
    seed: u64,
    id: &ThreadId,
    set: &Stores,
    entries: &[ThreadLogEntry],
    tally: &mut Tally,
) {
    let full: Vec<ThreadLogEntry> = set.stores[READY].read_after(id, None).unwrap();
    // Full-read oracles on the whole saved log (it includes the creation entries).
    let summary = set.stores[READY].control_summary(id).unwrap().unwrap();
    if summary.logged_mode != from_log(&full) || summary.waiting_mode != waiting_from_log(&full) {
        tally
            .mode_mismatch
            .push(format!("seed {seed} at {}", entries.len()));
    }
    let grants = ThreadGrants::from_log(&full);
    for grant in GRANTS {
        if set.stores[READY].has_thread_grant(id, grant).unwrap() != grants.contains(Some(grant)) {
            tally
                .grant_oracle_mismatch
                .push(format!("seed {seed} at {} grant {grant}", entries.len()));
        }
    }
    // Live semantics: a task opened at each earlier point.
    for open in [0, full.len() / 3, full.len() / 2, full.len()] {
        let opened_through = open.checked_sub(1).map(|index| full[index].seq);
        let old = old_live_grants(&full, open);
        for grant in GRANTS {
            let new = set.stores[READY]
                .thread_grant_at(id, grant, opened_through)
                .unwrap();
            let was = old.contains(grant);
            if new && !was {
                tally.live_grant_more.push(format!(
                    "seed {seed} at {} open {open} grant {grant}",
                    full.len()
                ));
            } else if !new && was {
                tally.live_grant_less.push(format!(
                    "seed {seed} at {} open {open} grant {grant}",
                    full.len()
                ));
            }
        }
    }
    let owners = Ownership::from_log(&full);
    for native in ["n0", "n1", "n2"] {
        let saved = set.stores[READY]
            .native_owner(id, summary.session_scope, native)
            .unwrap();
        if saved != owners.owner(native) {
            tally.owner_mismatch.push(format!(
                "seed {seed} at {} {native}: {saved:?} vs {:?}",
                full.len(),
                owners.owner(native)
            ));
        }
    }
    compare_repairs(seed, id, set, entries.len(), tally);
}

fn compare_repairs(seed: u64, id: &ThreadId, set: &Stores, prefix: usize, tally: &mut Tally) {
    // Restart repair: ready facts against the legacy suffix fold.
    let journal = ProcessJournal::open(&set.paths[READY]);
    let mut repairs = Vec::new();
    for index in [READY, LEGACY] {
        let projection = set.stores[index].thread(id).unwrap().unwrap().projection;
        let journal_for = if index == READY {
            &journal
        } else {
            &ProcessJournal::open(&set.paths[index])
        };
        let counter = avcode_storage::read_counts::CountReads::start(&set.paths[index]);
        let mut repair =
            recover_thread(&set.stores[index], id, projection, journal_for, None).unwrap();
        let read = counter.take();
        if index == READY && read.rows != 0 {
            tally
                .ready_reads
                .push(format!("seed {seed} at {prefix}: {} rows", read.rows));
        }
        if index == LEGACY {
            tally.legacy_rows += read.rows;
        }
        for entry in &mut repair {
            entry.time_ms = 0;
        }
        repairs.push(strip(repair));
    }
    tally.repairs_compared += 1;
    if repairs[0] != repairs[1] {
        tally.repair_mismatch.push(format!(
            "seed {seed} at {prefix}:\n  ready  {:?}\n  legacy {:?}",
            repairs[0], repairs[1]
        ));
    }
}

fn check_memory(
    seed: u64,
    id: &ThreadId,
    set: &Stores,
    memory: &avcode_storage::MemoryControl,
    tally: &mut Tally,
) {
    let disk = &set.stores[READY];
    let summary = disk.control_summary(id).unwrap().unwrap();
    let left = format!(
        "{:?}",
        (
            summary.last,
            summary.turn,
            summary.logged_mode,
            summary.waiting_mode,
            &summary.reported_model,
            summary.session_scope
        )
    );
    let m = &memory.summary;
    let right = format!(
        "{:?}",
        (
            m.last,
            m.turn,
            m.logged_mode,
            m.waiting_mode,
            &m.reported_model,
            m.session_scope
        )
    );
    if left != right {
        tally
            .memory_mismatch
            .push(format!("seed {seed} summary {left} vs {right}"));
    }
    let last = summary.last.map_or(0, |seq| seq.0);
    for open in [0, last / 3, last / 2, last] {
        let opened = (open > 0).then_some(Seq(open));
        for grant in GRANTS {
            if disk.thread_grant_at(id, grant, opened).unwrap() != memory.grant_at(grant, opened) {
                tally
                    .memory_mismatch
                    .push(format!("seed {seed} grant {grant} open {open}"));
            }
        }
    }
    for native in ["n0", "n1", "n2"] {
        let left = disk
            .native_owner(id, summary.session_scope, native)
            .unwrap();
        let right = memory.owner(summary.session_scope, native);
        if left != right {
            tally
                .memory_mismatch
                .push(format!("seed {seed} owner {native} {left:?} vs {right:?}"));
        }
    }
}

#[test]
fn control_facts_match_full_read_oracles() {
    parity(4, 96);
}

#[test]
#[ignore = "200 randomized seeds against ready, legacy and in-memory control facts"]
fn control_facts_match_full_read_oracles_long() {
    parity(200, 300);
}

#[expect(
    clippy::print_stdout,
    reason = "prints parity coverage and restart reads"
)]
fn parity(seeds: u64, len: usize) {
    let mut tally = Tally::default();
    for seed in 1..=seeds {
        run_seed(seed, len, &mut tally);
    }
    println!(
        "{seeds} seeds, {} checkpoints, {} legacy restart rows",
        tally.checkpoints, tally.legacy_rows
    );
    for (name, mismatches) in [
        ("repairs", &tally.repair_mismatch),
        ("prepared facts", &tally.prepared_mismatch),
        ("historical grants", &tally.grant_oracle_mismatch),
        ("added live grants", &tally.live_grant_more),
        ("missing live grants", &tally.live_grant_less),
        ("native owners", &tally.owner_mismatch),
        ("modes", &tally.mode_mismatch),
        ("ready reads", &tally.ready_reads),
        ("memory facts", &tally.memory_mismatch),
    ] {
        assert!(mismatches.is_empty(), "{name}: {:?}", mismatches.first());
    }
}
