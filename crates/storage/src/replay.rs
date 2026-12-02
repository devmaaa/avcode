//! Bounded backward reads of the thread log.

use std::borrow::Cow;

use avcode_events::{
    ReplayGap, ReplayPage, Seq, ThreadEvent, ThreadId, ThreadLogEntry, ThreadLogPage,
};
use rusqlite::{Connection, Transaction, params, types::ValueRef};

use crate::error::unsigned_integer;
use crate::thread_log::decode_entry;
use crate::tool_payload::json_size;
use crate::{StorageError, Store};

pub const MAX_REPLAY_ENTRIES: u32 = 512;
pub const MAX_REPLAY_ENTRY_BYTES: u64 = 256 * 1024;
pub const MAX_REPLAY_PAGE_BYTES: u64 = 1024 * 1024;
// Each gap takes at most 64 bytes in JSON. The other metadata is at most
// three cursors, keys and punctuation.
// A JSON control character can expand to six bytes. Preserve the opening
// sequence and the complete prompt together, including its event envelope.
const MAX_OPENING_ENTRY_BYTES: u64 = 6 * avcode_events::MAX_PROMPT_BYTES as u64 + 256;
const PAGE_METADATA_BYTES: u64 = 64 * (MAX_REPLAY_ENTRIES as u64 + 1) + 256;

// The predicates match the partial indexes in migration 006 so turn
// boundaries can be found without reading the contents of their entries.
const BOUNDARIES: &str = "SELECT
    (SELECT seq FROM thread_log INDEXED BY thread_turn_starts
     WHERE thread_id = ?1 AND seq <= ?2 AND CASE WHEN json_valid(event_json)
     THEN json_extract(event_json, '$.type') IN ('user_message', 'engine_message')
          AND json_type(event_json, '$.text') = 'text'
     ELSE 0 END ORDER BY seq DESC LIMIT 1),
    (SELECT seq FROM thread_log INDEXED BY thread_turn_ends
     WHERE thread_id = ?1 AND seq <= ?2 AND CASE WHEN json_valid(event_json)
     THEN json_extract(event_json, '$.type') = 'turn_end'
          AND json_type(event_json, '$.reason') = 'text'
     ELSE 0 END ORDER BY seq DESC LIMIT 1)";

const PAGE: &str = "SELECT seq, time_ms,
    CASE
      WHEN octet_length(event_json) <= ?5 THEN event_json
      WHEN octet_length(event_json) <= ?7 AND json_valid(event_json) THEN
        CASE
          WHEN json_extract(event_json, '$.type') IN ('tool_call', 'tool_call_update', 'native_subagent_entry') THEN event_json
          WHEN octet_length(event_json) <= ?6 AND json_extract(event_json, '$.type') IN ('user_message', 'engine_message') THEN event_json
        END
    END,
    octet_length(event_json) FROM thread_log
    WHERE thread_id = ?1 AND seq > ?2 AND seq <= ?3 ORDER BY seq DESC LIMIT ?4";

pub(crate) fn validate_schema(connection: &Connection) -> rusqlite::Result<()> {
    connection.prepare_cached(PAGE)?;
    connection.prepare_cached(BOUNDARIES)?;
    Ok(())
}

impl Store {
    /// Reads one page through the thread-log index without decoding earlier pages.
    pub fn read_page(
        &self,
        thread: &ThreadId,
        after: Option<Seq>,
        range: ReplayPage,
    ) -> Result<ThreadLogPage, StorageError> {
        let snapshot = self.connection.unchecked_transaction()?;
        read_page(&snapshot, thread, after, range)
    }
}

fn read_page(
    snapshot: &Transaction<'_>,
    thread: &ThreadId,
    after: Option<Seq>,
    range: ReplayPage,
) -> Result<ThreadLogPage, StorageError> {
    let last = crate::thread_log::last_seq(snapshot, thread)?;
    let mut page = ReplayWindow::new(last, after, range);
    let mut statement = snapshot.prepare_cached(PAGE)?;
    let mut rows = statement.query(params![
        thread.as_str(),
        page.after.0 as i64,
        page.through.0 as i64,
        (page.limit + 1) as i64,
        MAX_REPLAY_ENTRY_BYTES as i64,
        MAX_OPENING_ENTRY_BYTES as i64,
        crate::tool_payload::REVIEW_BYTES,
    ])?;
    let mut bytes_decoded = 0;
    while let Some(row) = rows.next()? {
        if page.entries.len() == page.limit {
            page.has_older = true;
            break;
        }
        let bytes = unsigned_integer(3, row.get(3)?)?;
        let entry = if matches!(row.get_ref(2)?, ValueRef::Null) && bytes > MAX_REPLAY_ENTRY_BYTES {
            ThreadLogEntry {
                seq: Seq(unsigned_integer(0, row.get(0)?)?),
                time_ms: unsigned_integer(1, row.get(1)?)?,
                event: ThreadEvent::LogEntryTooLarge {
                    original_bytes: bytes,
                },
            }
        } else {
            bytes_decoded += bytes;
            if bytes_decoded > MAX_REPLAY_PAGE_BYTES && !page.entries.is_empty() {
                page.has_older = true;
                break;
            }
            decode_entry(row)?
        };
        if !page.push(Cow::Owned(entry)) {
            break;
        }
    }
    let (before, after) = match (page.entries.last(), page.entries.first()) {
        (Some(oldest), Some(newest)) => (
            open_turn(snapshot, thread, Seq(oldest.seq.0 - 1))?,
            open_turn(snapshot, thread, newest.seq)?,
        ),
        _ => (None, None),
    };
    Ok(page.finish(before, after))
}

fn open_turn(
    connection: &Connection,
    thread: &ThreadId,
    through: Seq,
) -> Result<Option<Seq>, StorageError> {
    Ok(connection.prepare_cached(BOUNDARIES)?.query_row(
        params![thread.as_str(), through.0 as i64],
        |row| {
            let start = row.get::<_, Option<i64>>(0)?;
            let end = row.get::<_, Option<i64>>(1)?;
            start
                .filter(|start| Some(*start) > end)
                .map(|seq| unsigned_integer(0, seq).map(Seq))
                .transpose()
        },
    )?)
}

/// Builds the same bounded page for a scripted in-memory log.
pub fn page_from_entries(
    entries: &[ThreadLogEntry],
    after: Option<Seq>,
    range: ReplayPage,
) -> ThreadLogPage {
    let mut page = ReplayWindow::new(entries.last().map(|entry| entry.seq), after, range);
    let end = entries.partition_point(|entry| entry.seq <= page.through);
    for entry in entries[..end]
        .iter()
        .rev()
        .take_while(|entry| entry.seq > after.unwrap_or(Seq(0)))
    {
        if !page.push(crate::preview_tool_entry(entry)) {
            break;
        }
    }
    let (before, after) = match page.entries.last() {
        Some(oldest) => {
            let start = entries.partition_point(|entry| entry.seq < oldest.seq);
            (
                open_turn_in(&entries[..start]),
                open_turn_in(&entries[..end]),
            )
        }
        None => (None, None),
    };
    page.finish(before, after)
}

fn open_turn_in(entries: &[ThreadLogEntry]) -> Option<Seq> {
    entries
        .iter()
        .rev()
        .find_map(|entry| match &entry.event {
            event if event.opens_turn() => Some(Some(entry.seq)),
            ThreadEvent::TurnEnd { .. } => Some(None),
            _ => None,
        })
        .flatten()
}

struct ReplayWindow {
    after: Seq,
    through: Seq,
    limit: usize,
    bytes: u64,
    entries: Vec<ThreadLogEntry>,
    has_older: bool,
}

impl ReplayWindow {
    fn new(last: Option<Seq>, after: Option<Seq>, range: ReplayPage) -> Self {
        let last = last.unwrap_or(Seq(0));
        let through = range
            .before
            .map_or(last, |before| Seq(before.0.saturating_sub(1)).min(last));
        Self {
            after: after.unwrap_or(Seq(0)).min(through),
            through,
            limit: range.limit.clamp(1, MAX_REPLAY_ENTRIES) as usize,
            bytes: 0,
            entries: Vec::new(),
            has_older: false,
        }
    }

    fn push(&mut self, entry: Cow<'_, ThreadLogEntry>) -> bool {
        if self.entries.len() == self.limit {
            self.has_older = true;
            return false;
        }
        let size = json_size(entry.as_ref());
        let opening = entry.event.opens_turn();
        let entry_budget = if opening {
            MAX_OPENING_ENTRY_BYTES
        } else {
            MAX_REPLAY_ENTRY_BYTES
        };
        let (entry, size) = if size > entry_budget {
            let marker = ThreadLogEntry {
                seq: entry.seq,
                time_ms: entry.time_ms,
                event: ThreadEvent::LogEntryTooLarge {
                    original_bytes: json_size(&entry.event),
                },
            };
            let size = json_size(&marker);
            (Cow::Owned(marker), size)
        } else {
            (entry, size)
        };
        // Count the comma and reserve room for bounded page metadata.
        let budget = if opening && self.entries.is_empty() {
            MAX_REPLAY_PAGE_BYTES.max(MAX_OPENING_ENTRY_BYTES + 1 + PAGE_METADATA_BYTES)
        } else {
            MAX_REPLAY_PAGE_BYTES
        };
        if self.bytes + size + 1 + PAGE_METADATA_BYTES > budget {
            self.has_older = true;
            return false;
        }
        self.bytes += size + 1;
        self.entries.push(entry.into_owned());
        true
    }

    fn finish(
        mut self,
        turn_started_before: Option<Seq>,
        turn_open_after: Option<Seq>,
    ) -> ThreadLogPage {
        self.entries.reverse();
        let lower = if self.has_older {
            self.entries
                .first()
                .map_or(self.after, |entry| Seq(entry.seq.0 - 1))
        } else {
            self.after
        };
        let gaps = sequence_gaps(&self.entries, lower, self.through);
        let older_before = self
            .has_older
            .then(|| self.entries.first().map(|entry| entry.seq))
            .flatten();
        ThreadLogPage {
            entries: self.entries,
            older_before,
            turn_started_before,
            turn_open_after,
            gaps,
        }
    }
}

fn sequence_gaps(entries: &[ThreadLogEntry], after: Seq, through: Seq) -> Vec<ReplayGap> {
    let mut gaps = Vec::new();
    let mut after = after;
    for entry in entries {
        if let Some(gap) = gap_before(after, entry.seq.0) {
            gaps.push(gap);
        }
        after = entry.seq;
    }
    if let Some(gap) = gap_before(after, through.0.saturating_add(1)) {
        gaps.push(gap);
    }
    gaps
}

fn gap_before(after: Seq, next: u64) -> Option<ReplayGap> {
    let first = after.0.saturating_add(1);
    (first < next).then(|| ReplayGap {
        first: Seq(first),
        last: Seq(next - 1),
    })
}
