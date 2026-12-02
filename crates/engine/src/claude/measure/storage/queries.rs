//! Count saved events, original payloads and the pages the usual reader returns.

use std::path::Path;

use avcode_events::{ReplayPage, Seq, ThreadEvent, ThreadId};
use avcode_storage::Store;
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};

use super::{Result, Session};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Page {
    pub entries: u64,
    pub json_bytes: u64,
    pub first: Option<Seq>,
    pub last: Option<Seq>,
    pub gap_ranges: usize,
    pub oversized: usize,
    pub unreadable: usize,
}

pub(super) fn complete(database: &Path, sessions: &mut [Session]) -> Result<()> {
    let connection = Connection::open_with_flags(database, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let store = Store::open(database)?;
    for session in sessions {
        let id = session.id();
        (session.entries, session.log_bytes) = totals(&connection, &id, "thread_log")?;
        (session.payloads, session.payload_bytes) = totals(&connection, &id, "tool_payloads")?;
        session.pages_128 = pages(&store, &connection, &id, 128)?;
        session.pages_512 = pages(&store, &connection, &id, 512)?;
    }
    Ok(())
}

fn totals(connection: &Connection, id: &ThreadId, table: &str) -> Result<(u64, u64)> {
    let (entries, bytes): (i64, i64) = connection.query_row(
        &format!("SELECT count(*), coalesce(sum(coalesce(decoded_bytes, octet_length(event_json))), 0) FROM {table} WHERE thread_id = ?1"),
        [id.as_str()],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    Ok((u64::try_from(entries)?, u64::try_from(bytes)?))
}

fn pages(store: &Store, connection: &Connection, id: &ThreadId, limit: u32) -> Result<Vec<Page>> {
    let mut counts = Vec::new();
    let mut before = None;
    loop {
        let page = store.read_page(
            id,
            None,
            ReplayPage {
                before,
                limit,
                forward: false,
            },
        )?;
        let last = page.entries.last().map(|entry| entry.seq);
        let json_bytes = page
            .entries
            .iter()
            .filter_map(|entry| match entry.event {
                ThreadEvent::LogEntryTooLarge { .. } => None,
                _ => Some(entry.seq),
            })
            .try_fold(0, |sum, seq| -> Result<u64> {
                let bytes: i64 = connection.query_row(
                "SELECT coalesce(decoded_bytes, octet_length(event_json)) FROM thread_log WHERE thread_id = ?1 AND seq = ?2",
                    (id.as_str(), i64::try_from(seq.0)?), |row| row.get(0),
            )?;
                Ok(sum + u64::try_from(bytes)?)
            })?;
        counts.push(Page {
            entries: page.entries.len() as u64,
            json_bytes,
            first: page.entries.first().map(|entry| entry.seq),
            last,
            gap_ranges: page.gaps.len(),
            oversized: page
                .entries
                .iter()
                .filter(|entry| matches!(entry.event, ThreadEvent::LogEntryTooLarge { .. }))
                .count(),
            unreadable: page
                .entries
                .iter()
                .filter(|entry| matches!(entry.event, ThreadEvent::LogEntryUnreadable))
                .count(),
        });
        before = page.older_before;
        if before.is_none() {
            return Ok(counts);
        }
    }
}

/// The last two completed-by-the-log turns, using the same retained previews as replay.
pub fn replay_turns(database: &Path, id: &ThreadId) -> Result<Vec<ThreadEvent>> {
    let store = Store::open(database)?;
    let mut entries = Vec::new();
    let mut before = None;
    let mut opened = 0;
    loop {
        let page = store.read_page(
            id,
            None,
            ReplayPage {
                before,
                limit: 128,
                forward: false,
            },
        )?;
        for entry in page.entries.into_iter().rev() {
            opened += usize::from(entry.event.opens_turn());
            entries.push(entry.event);
            if opened == 2 {
                entries.reverse();
                return Ok(entries);
            }
        }
        before = page.older_before;
        if before.is_none() {
            return Err("the stream case requires two saved turns".into());
        }
    }
}
