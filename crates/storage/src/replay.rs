//! Bounded keyset reads of the thread log.

use std::borrow::Cow;

use avcode_events::{
    ReplayGap, ReplayPage, Seq, ThreadEvent, ThreadId, ThreadLogEntry, ThreadLogPage,
};
use rusqlite::{Connection, Transaction, params, types::ValueRef};

use crate::error::unsigned_integer;
use crate::frame::Decoder;
use crate::log_facts::{INVALID_OPENING, LEGACY_TOOL, TURN_START};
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

// Match the partial index predicates to seek boundaries without reading bodies.
const BOUNDARIES: &str = "SELECT
    (SELECT seq FROM thread_log INDEXED BY thread_turn_starts
     WHERE thread_id = ?1 AND seq <= ?2 AND read_class = 1 ORDER BY seq DESC LIMIT 1),
    (SELECT seq FROM thread_log INDEXED BY thread_turn_ends
     WHERE thread_id = ?1 AND seq <= ?2 AND read_class = 3 ORDER BY seq DESC LIMIT 1)";

const PAGE: &str = "SELECT seq, time_ms,
    CASE
        WHEN codec = 0 AND octet_length(event_json) <=
            CASE read_class WHEN 1 THEN ?6 WHEN 4 THEN ?6 WHEN 2 THEN ?7 ELSE ?5 END
            THEN event_json
        WHEN codec = 1 AND decoded_bytes BETWEEN 1 AND
            CASE read_class WHEN 1 THEN ?6 WHEN 4 THEN ?6 WHEN 2 THEN ?7 ELSE ?5 END
            AND octet_length(event_json) <= decoded_bytes
            THEN event_json
    END,
    codec, decoded_bytes, read_class,
    CASE WHEN codec = 0 AND (typeof(event_json) = 'text'
        OR (decoded_bytes IS NULL AND typeof(event_json) = 'blob' AND octet_length(event_json) > ?7))
        THEN octet_length(event_json) END
    FROM thread_log WHERE thread_id = ?1 AND seq > ?2 AND seq <= ?3";

pub(crate) fn entry_body_limit(class: i64) -> usize {
    match class {
        TURN_START | INVALID_OPENING => MAX_OPENING_ENTRY_BYTES as usize,
        LEGACY_TOOL => crate::tool_payload::REVIEW_BYTES as usize,
        _ => MAX_REPLAY_ENTRY_BYTES as usize,
    }
}

fn page_sql(forward: bool) -> String {
    let order = if forward { "ASC" } else { "DESC" };
    format!("{PAGE} ORDER BY seq {order} LIMIT ?4")
}

pub(crate) fn validate_schema(connection: &Connection) -> rusqlite::Result<()> {
    connection.prepare_cached(&page_sql(false))?;
    connection.prepare_cached(&page_sql(true))?;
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
        let page = read_page(&snapshot, thread, after, range)?;
        #[cfg(feature = "test-support")]
        crate::read_counts::measure(self, &page.entries);
        Ok(page)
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
    let mut statement = snapshot.prepare_cached(&page_sql(range.forward))?;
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
    let mut decoder = Decoder::default();
    while let Some(row) = rows.next()? {
        if page.entries.len() == page.limit {
            page.has_more = true;
            break;
        }
        let raw_bytes = row.get::<_, Option<i64>>(6)?.map(|bytes| bytes as u64);
        let omitted = matches!(row.get_ref(2)?, ValueRef::Null);
        let entry = if let Some(bytes) =
            raw_bytes.filter(|bytes| omitted && *bytes > MAX_REPLAY_ENTRY_BYTES)
        {
            ThreadLogEntry {
                seq: Seq(unsigned_integer(0, row.get(0)?)?),
                time_ms: unsigned_integer(1, row.get(1)?)?,
                event: ThreadEvent::LogEntryTooLarge {
                    original_bytes: bytes,
                },
            }
        } else {
            if !omitted {
                bytes_decoded +=
                    raw_bytes.unwrap_or(row.get::<_, Option<i64>>(4)?.unwrap_or(0) as u64);
                if bytes_decoded > MAX_REPLAY_PAGE_BYTES && !page.entries.is_empty() {
                    page.has_more = true;
                    break;
                }
            }
            decode_entry(row, &mut decoder, entry_body_limit(row.get(5)?))?
        };
        if !page.push(Cow::Owned(entry)) {
            break;
        }
    }
    page.order_entries();
    let (before, after) = match (page.entries.first(), page.entries.last()) {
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
    page_from_indexed_entries(entries, after, range, |through| {
        let end = entries.partition_point(|entry| entry.seq <= through);
        open_turn_in(&entries[..end])
    })
}

/// Builds an in-memory page using a separately indexed turn boundary lookup.
pub fn page_from_indexed_entries(
    entries: &[ThreadLogEntry],
    after: Option<Seq>,
    range: ReplayPage,
    open_turn: impl Fn(Seq) -> Option<Seq>,
) -> ThreadLogPage {
    let mut page = ReplayWindow::new(entries.last().map(|entry| entry.seq), after, range);
    let start = entries.partition_point(|entry| entry.seq <= page.after);
    let end = entries.partition_point(|entry| entry.seq <= page.through);
    let mut selected = entries[start..end].iter();
    while let Some(entry) = if range.forward {
        selected.next()
    } else {
        selected.next_back()
    } {
        if !page.push(crate::preview_tool_entry(entry)) {
            break;
        }
    }
    page.order_entries();
    let (before, after) = match (page.entries.first(), page.entries.last()) {
        (Some(oldest), Some(newest)) => (
            open_turn(Seq(oldest.seq.0.saturating_sub(1))),
            open_turn(newest.seq),
        ),
        _ => (None, None),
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
    has_more: bool,
    forward: bool,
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
            has_more: false,
            forward: range.forward,
        }
    }

    fn push(&mut self, entry: Cow<'_, ThreadLogEntry>) -> bool {
        if self.entries.len() == self.limit {
            self.has_more = true;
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
            self.has_more = true;
            return false;
        }
        self.bytes += size + 1;
        self.entries.push(entry.into_owned());
        true
    }

    fn order_entries(&mut self) {
        if !self.forward {
            self.entries.reverse();
        }
    }

    fn finish(
        self,
        turn_started_before: Option<Seq>,
        turn_open_after: Option<Seq>,
    ) -> ThreadLogPage {
        let lower = if self.has_more && !self.forward {
            self.entries
                .first()
                .map_or(self.after, |entry| Seq(entry.seq.0 - 1))
        } else {
            self.after
        };
        let through = if self.has_more && self.forward {
            self.entries.last().map_or(lower, |entry| entry.seq)
        } else {
            self.through
        };
        let gaps = sequence_gaps(&self.entries, lower, through);
        let older_before = (self.has_more && !self.forward)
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
