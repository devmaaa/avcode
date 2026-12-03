use std::collections::HashMap;

use avcode_events::{Seq, ThreadActivity, ThreadEvent, ThreadId, ThreadLogEntry};
use rusqlite::types::ToSqlOutput;
use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};

use crate::error::{sqlite_integer, unsigned_integer};
use crate::frame::{Decoder, Encoder, parse_event};
use crate::projection::{
    ToolInThread, affects_summary, immediately_resolved, project, touch_summary,
};
use crate::threads::{
    advance_activity_order, list_records_before_activity, read_record_before, write_projection,
};
use crate::{StorageError, Store, ThreadRecord};
use crate::{log_facts, replay::entry_body_limit};

pub const MAX_PERMISSION_REVIEW_BYTES: usize = 4 * 1024 * 1024;

const READ_AFTER: &str = "SELECT seq, time_ms,
    CASE WHEN codec = 0 OR (codec = 1 AND octet_length(event_json) <= ?3) THEN event_json END,
    codec, decoded_bytes, read_class FROM thread_log
    WHERE thread_id = ?1 AND seq > ?2
    AND NOT (?4 AND EXISTS (SELECT 1 FROM oversized_native_entries
                           WHERE thread_id = ?1 AND seq = thread_log.seq))
    ORDER BY seq";

impl Store {
    /// Saves the replacement harness session and its visible notice together.
    pub fn replace_harness_session(
        &mut self,
        thread: &ThreadId,
        id: &str,
        notice: &ThreadLogEntry,
    ) -> Result<(), StorageError> {
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        append_entries(&transaction, &[(thread, notice)])?;
        transaction.execute(
            "UPDATE threads SET harness_session_id = ?2 WHERE id = ?1",
            params![thread.as_str(), id],
        )?;
        transaction.commit()?;
        Ok(())
    }

    /// Commits one entry and the thread's activity time together.
    pub fn append(
        &mut self,
        thread: &ThreadId,
        entry: &ThreadLogEntry,
    ) -> Result<(), StorageError> {
        self.append_batch(&[(thread, entry)])
    }

    /// Commits entries from one or more threads in a single transaction.
    ///
    /// Threads must already exist and each thread's entries must occur in
    /// sequence order within the batch. Sequence checks run under the write
    /// lock. A rejected entry rolls back the whole batch.
    pub fn append_batch(
        &mut self,
        entries: &[(&ThreadId, &ThreadLogEntry)],
    ) -> Result<(), StorageError> {
        if entries.is_empty() {
            return Ok(());
        }
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        append_entries(&transaction, entries)?;
        transaction.commit()?;
        Ok(())
    }

    /// Commits a batch and returns the changed previews in input order.
    pub fn append_batch_with_previews(
        &mut self,
        entries: &[(&ThreadId, &ThreadLogEntry)],
    ) -> Result<Vec<Option<ThreadLogEntry>>, StorageError> {
        self.append_with_checkpoints(entries, &[])
    }

    /// Commits the current terminal checkpoints and their related log entries together.
    pub fn append_with_checkpoints(
        &mut self,
        entries: &[(&ThreadId, &ThreadLogEntry)],
        checkpoints: &[(&ThreadId, &crate::TerminalCheckpoint)],
    ) -> Result<Vec<Option<ThreadLogEntry>>, StorageError> {
        self.append_with_results(entries, checkpoints, &[])
    }

    /// Commits an assignment result with the ending it describes.
    pub fn append_with_results(
        &mut self,
        entries: &[(&ThreadId, &ThreadLogEntry)],
        checkpoints: &[(&ThreadId, &crate::TerminalCheckpoint)],
        results: &[(&ThreadId, &crate::AssignmentResult)],
    ) -> Result<Vec<Option<ThreadLogEntry>>, StorageError> {
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        crate::terminal_checkpoints::write_latest(&transaction, checkpoints)?;
        let mut previews = Vec::with_capacity(entries.len());
        write_entries(&transaction, entries, |preview| previews.push(preview))?;
        for (thread, result) in results {
            crate::control::delegation::save(&transaction, thread, result)?;
        }
        transaction.commit()?;
        Ok(previews)
    }

    /// Returns all entries after a sequence number, or from the start for `None`.
    pub fn read_after(
        &self,
        thread: &ThreadId,
        after: Option<Seq>,
    ) -> Result<Vec<ThreadLogEntry>, StorageError> {
        self.last_seq(thread)?;
        let entries = read_entries(&self.connection, thread, after, false)?;
        #[cfg(feature = "test-support")]
        crate::read_counts::measure(self, &entries);
        Ok(entries)
    }

    /// Reads the live turn for repair. The native work index supplies the tool
    /// states for oversized legacy native entries.
    #[cfg(test)]
    pub(crate) fn read_for_restart(
        &self,
        thread: &ThreadId,
        after: Option<Seq>,
    ) -> Result<Vec<ThreadLogEntry>, StorageError> {
        self.last_seq(thread)?;
        let entries = read_entries(&self.connection, thread, after, true)?;
        #[cfg(feature = "test-support")]
        crate::read_counts::measure(self, &entries);
        Ok(entries)
    }

    /// Reads one exact permission dependency, independent of the history page limits.
    pub fn read_permission_entry(
        &self,
        thread: &ThreadId,
        seq: Seq,
    ) -> Result<Option<ThreadLogEntry>, StorageError> {
        let mut statement = self.connection.prepare_cached(
            "SELECT seq, time_ms,
                 CASE WHEN octet_length(event_json) <= ?3 THEN event_json END,
                 codec, decoded_bytes, read_class FROM thread_log
             WHERE thread_id = ?1 AND seq = ?2
                 AND (codec != 0 OR octet_length(event_json) <= ?3)",
        )?;
        let mut rows = statement.query(params![
            thread.as_str(),
            sqlite_integer("seq", seq.0)?,
            MAX_PERMISSION_REVIEW_BYTES as i64
        ])?;
        rows.next()?
            .map(|row| decode_entry(row, &mut Decoder::default(), MAX_PERMISSION_REVIEW_BYTES))
            .transpose()
    }

    /// Returns the last entry's number, or `None` for an existing, empty thread.
    pub fn last_seq(&self, thread: &ThreadId) -> Result<Option<Seq>, StorageError> {
        last_seq(&self.connection, thread)
    }
}

fn read_entries(
    connection: &Connection,
    thread: &ThreadId,
    after: Option<Seq>,
    restart: bool,
) -> Result<Vec<ThreadLogEntry>, StorageError> {
    // A cursor past the signed integer range is past every stored entry.
    let after = after.map_or(0, |seq| i64::try_from(seq.0).unwrap_or(i64::MAX));
    let mut statement = connection.prepare_cached(READ_AFTER)?;
    let mut rows = statement.query(params![
        thread.as_str(),
        after,
        crate::tool_payload::REVIEW_BYTES,
        restart
    ])?;
    let mut entries = Vec::new();
    let mut decoder = Decoder::default();
    while let Some(row) = rows.next()? {
        entries.push(decode_entry(row, &mut decoder, usize::MAX)?);
    }
    Ok(entries)
}

pub(super) fn decode_entry(
    row: &Row<'_>,
    decoder: &mut Decoder,
    limit: usize,
) -> Result<ThreadLogEntry, StorageError> {
    let frame_limit = limit.min(entry_body_limit(row.get(5)?));
    let event = decoder
        .read(row, 2, limit, frame_limit)?
        .and_then(|json| parse_event(json).ok())
        .unwrap_or(ThreadEvent::LogEntryUnreadable);
    let entry = ThreadLogEntry {
        seq: Seq(unsigned_integer(0, row.get(0)?)?),
        time_ms: unsigned_integer(1, row.get(1)?)?,
        event,
    };
    Ok(match crate::preview_tool_entry(&entry) {
        std::borrow::Cow::Owned(preview) => preview,
        std::borrow::Cow::Borrowed(_) => entry,
    })
}

pub(crate) fn append_entries(
    transaction: &Transaction<'_>,
    entries: &[(&ThreadId, &ThreadLogEntry)],
) -> Result<(), StorageError> {
    write_entries(transaction, entries, |_| {})
}

fn write_entries(
    transaction: &Transaction<'_>,
    entries: &[(&ThreadId, &ThreadLogEntry)],
    mut collect_preview: impl FnMut(Option<ThreadLogEntry>),
) -> Result<(), StorageError> {
    let mut encoder = Encoder::default();
    let mut control = HashMap::new();
    for (index, &(thread, entry)) in entries.iter().enumerate() {
        let (preview, original) = crate::tool_payload::prepare_tool_entry(entry);
        let inline = preview.as_ref().unwrap_or(entry);
        EncodedEntry::new(thread, inline)?.insert(transaction, &mut encoder, &inline.event)?;
        crate::terminal_checkpoints::remove_superseded(transaction, thread, entry)?;
        let fold = match control.entry(thread) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => entry.insert(
                crate::control::read(transaction, thread.as_str())?.map(crate::control::Fold::new),
            ),
        };
        if let Some(fold) = fold {
            fold.observe(transaction, thread.as_str(), inline)?;
        } else {
            crate::native_restart::observe(transaction, thread.as_str(), entry)?;
        }
        if let Some(original) = original {
            crate::tool_payload::retain_original(
                transaction,
                thread,
                entry.seq,
                &original,
                &mut encoder,
            )?;
        }
        collect_preview(preview);
        if affects_summary(&entry.event) {
            let next = entries
                .get(index + 1)
                .filter(|(id, _)| *id == thread)
                .map(|(_, entry)| &entry.event);
            project_entry(
                transaction,
                thread,
                entry,
                immediately_resolved(&entry.event, next),
            )?;
        }
    }
    for (thread, fold) in control {
        if let Some(fold) = fold {
            fold.save(transaction, thread.as_str())?;
        }
    }
    Ok(())
}

fn project_entry(
    transaction: &Transaction<'_>,
    thread: &ThreadId,
    entry: &ThreadLogEntry,
    resolved: bool,
) -> Result<(), StorageError> {
    if resolved {
        return Ok(());
    }
    let mut record = read_record_before(transaction, thread, Some(entry.seq))?
        .ok_or_else(|| StorageError::ThreadNotFound(thread.clone()))?;
    let title = summary_tool_title(transaction, &record, entry)?;
    if project(&mut record, entry, title.as_deref(), false) {
        if matches!(entry.event, ThreadEvent::WorkingFolderRebound { .. }) {
            transaction.execute(
                "UPDATE threads SET working_directory = ?2, harness_session_id = NULL WHERE id = ?1",
                params![thread.as_str(), record.working_directory],
            )?;
        }
        write_projection(transaction, &record)?;
        advance_activity_order(transaction, thread)?;
    }
    Ok(())
}

fn summary_tool_title(
    connection: &Connection,
    record: &ThreadRecord,
    entry: &ThreadLogEntry,
) -> Result<Option<String>, StorageError> {
    match &entry.event {
        ThreadEvent::PermissionRequest {
            tool_call,
            subagent,
            ..
        } => tool_title(
            connection,
            &record.info.id,
            (subagent.as_deref(), tool_call),
            record.projection.turn_started_seq,
            entry.seq,
            false,
        ),
        _ if record.info.parent.is_some() => {
            let Some(id) = record.projection.starting_tool(&entry.event) else {
                return Ok(None);
            };
            tool_title(
                connection,
                &record.info.id,
                (None, id),
                record.projection.turn_started_seq,
                entry.seq,
                true,
            )
        }
        _ => Ok(None),
    }
}

fn tool_title(
    connection: &Connection,
    thread: &ThreadId,
    (subagent, tool): ToolInThread<'_>,
    start: Option<Seq>,
    before: Seq,
    active_step: bool,
) -> Result<Option<String>, StorageError> {
    let start = sqlite_integer("turn_started_seq", start.map_or(0, |seq| seq.0))?;
    let before = sqlite_integer("permission_seq", before.0)?;
    Ok(log_facts::tool_title(
        connection,
        thread.as_str(),
        (subagent, tool),
        start,
        before,
        active_step,
    )?)
}

pub(crate) fn backfill_projections(transaction: &Transaction<'_>) -> Result<(), StorageError> {
    for mut record in list_records_before_activity(transaction)? {
        record.projection.read_through = last_seq(transaction, &record.info.id)?;
        replay_projection(
            transaction,
            &mut record,
            None,
            Some(crate::tool_payload::REVIEW_BYTES),
        )?;
        let updated_at = record.updated_at_ms;
        touch_summary(&mut record, updated_at);
        write_projection(transaction, &record)?;
    }
    Ok(())
}

pub(crate) fn rebuild_projection(
    connection: &Connection,
    record: &mut ThreadRecord,
    before: Option<Seq>,
) -> Result<(), StorageError> {
    let state = &mut record.projection;
    let unread = state.unread;
    let last_attention_seq = state.last_attention_seq;
    state.activity = ThreadActivity::Idle;
    state.stop_requested = false;
    state.pending_permissions.clear();
    state.pending_questions.clear();
    state.turn_started_seq = None;
    state.turn_started_at_ms = None;
    state.active_tools.clear();
    let saved_folder = record.working_directory.clone();
    let saved_session = record.harness_session_id.clone();
    let complete = replay_projection(connection, record, before, None)?;
    record.working_directory = saved_folder;
    record.harness_session_id = saved_session;
    let state = &mut record.projection;
    state.unread = unread;
    state.last_attention_seq = last_attention_seq;
    if !complete && state.has_live_turn() {
        // A missing entry may have already closed the turn. Startup must not
        // append a second end or an answer to a permission it cannot verify.
        state.activity = ThreadActivity::Unknown;
        state.stop_requested = false;
        state.pending_permissions.clear();
        state.pending_questions.clear();
        state.turn_started_seq = None;
        state.turn_started_at_ms = None;
        state.active_tools.clear();
    }
    Ok(())
}

fn replay_projection(
    connection: &Connection,
    record: &mut ThreadRecord,
    before: Option<Seq>,
    legacy_limit: Option<i64>,
) -> Result<bool, StorageError> {
    let saved_mode = record.permission_mode;
    let mut statement = connection.prepare_cached(
        "SELECT log.seq, log.time_ms, CASE
             WHEN native.seq IS NOT NULL THEN NULL
             WHEN codec = 0 AND (?4 IS NULL OR octet_length(event_json) <= ?4) THEN event_json
             WHEN codec = 1 AND octet_length(event_json) <= ?3 THEN event_json
         END, codec, decoded_bytes, read_class, native.seq IS NOT NULL
         FROM thread_log AS log
         LEFT JOIN oversized_native_entries AS native USING (thread_id, seq)
         WHERE log.thread_id = ?1 AND (?2 IS NULL OR log.seq < ?2) ORDER BY log.seq",
    )?;
    let before = before.map(|seq| sqlite_integer("seq", seq.0)).transpose()?;
    let mut rows = statement.query(params![
        record.info.id.as_str(),
        before,
        crate::tool_payload::REVIEW_BYTES,
        legacy_limit
    ])?;
    let mut decoder = Decoder::default();
    let mut read = || {
        rows.next()?
            .map(|row| {
                Ok::<_, StorageError>((
                    decode_entry(row, &mut decoder, usize::MAX)?,
                    row.get::<_, bool>(6)?,
                ))
            })
            .transpose()
    };
    let mut next = read()?;
    let mut expected = Seq::FIRST;
    let mut complete = true;
    while let Some((entry, known_native)) = next.take() {
        // Native entries cannot close the thread's turn or change a decision.
        complete &= entry.seq == expected
            && (known_native || !matches!(entry.event, ThreadEvent::LogEntryUnreadable));
        expected = entry.seq.next();
        next = read()?;
        if affects_summary(&entry.event) {
            let resolved =
                immediately_resolved(&entry.event, next.as_ref().map(|(next, _)| &next.event));
            let title = if resolved {
                None
            } else {
                summary_tool_title(connection, record, &entry)?
            };
            project(record, &entry, title.as_deref(), resolved);
        }
    }
    record.permission_mode = record.permission_mode.min(saved_mode);
    Ok(complete)
}

struct EncodedEntry<'a> {
    thread: &'a ThreadId,
    seq: Seq,
    time: i64,
    json: String,
}

impl<'a> EncodedEntry<'a> {
    fn new(thread: &'a ThreadId, entry: &ThreadLogEntry) -> Result<Self, StorageError> {
        Ok(Self {
            thread,
            seq: entry.seq,
            time: sqlite_integer("time_ms", entry.time_ms)?,
            json: serde_json::to_string(&entry.event)?,
        })
    }

    fn insert(
        &self,
        transaction: &Transaction<'_>,
        encoder: &mut Encoder,
        event: &ThreadEvent,
    ) -> Result<(), StorageError> {
        let expected = last_seq(transaction, self.thread)?.map_or(Seq::FIRST, Seq::next);
        if self.seq != expected {
            return Err(StorageError::SequenceMismatch {
                thread: self.thread.clone(),
                expected,
                actual: self.seq,
            });
        }
        let id = self.thread.as_str();
        let seq = sqlite_integer("seq", self.seq.0)?;
        let class = log_facts::read_class(event);
        let body = encoder.encode(self.json.as_bytes(), entry_body_limit(class));
        transaction
            .prepare_cached(
                "INSERT INTO thread_log (thread_id, seq, time_ms, event_json, codec, decoded_bytes, read_class)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )?
            .execute(params![id, seq, self.time, ToSqlOutput::Borrowed(body.data),
                body.codec, body.decoded_bytes, class])?;
        log_facts::store_title(transaction, id, seq, event)?;
        transaction
            .prepare_cached(
                "UPDATE threads SET updated_at_ms = ?2 WHERE id = ?1 AND updated_at_ms < ?2",
            )?
            .execute(params![id, self.time])?;
        Ok(())
    }
}

pub(crate) fn last_seq(
    connection: &Connection,
    thread: &ThreadId,
) -> Result<Option<Seq>, StorageError> {
    connection
        .prepare_cached(
            "SELECT (SELECT seq FROM thread_log WHERE thread_id = threads.id
                     ORDER BY seq DESC LIMIT 1)
             FROM threads WHERE id = ?1",
        )?
        .query_row([thread.as_str()], |row| {
            row.get::<_, Option<i64>>(0)?
                .map(|seq| unsigned_integer(0, seq).map(Seq))
                .transpose()
        })
        .optional()?
        .ok_or_else(|| StorageError::ThreadNotFound(thread.clone()))
}
