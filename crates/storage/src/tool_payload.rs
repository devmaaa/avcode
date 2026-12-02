//! Inline previews of tool content and access to saved originals.

use std::borrow::Cow;
use std::io::{self, Write};

use avcode_events::{
    NativeSubagentItem, Seq, ThreadEvent, ThreadId, ThreadLogEntry, ToolCall, ToolCallContent,
    ToolCallUpdate, ToolPayload,
};
use rusqlite::{Transaction, params, types::ToSqlOutput};

use crate::error::sqlite_integer;
use crate::frame::{Decoder, Encoder, parse_event};
use crate::{StorageError, Store};

#[cfg(test)]
mod tests;

/// Maximum encoded bytes of content, raw input and raw output in one tool event.
pub const TOOL_INLINE_BYTES: u64 = 64 * 1024;
/// Maximum encoded size of one original event read for review.
pub(crate) const REVIEW_BYTES: i64 = 8 * 1024 * 1024;

pub fn preview_tool_entry(entry: &ThreadLogEntry) -> Cow<'_, ThreadLogEntry> {
    match preview_with(entry, |event| {
        (json_size(event) <= REVIEW_BYTES as u64).then_some(())
    })
    .0
    {
        Some(preview) => Cow::Owned(preview),
        None => Cow::Borrowed(entry),
    }
}

pub(crate) fn prepare_tool_entry(
    entry: &ThreadLogEntry,
) -> (Option<ThreadLogEntry>, Option<String>) {
    preview_with(entry, review_json)
}

fn preview_with<T>(
    entry: &ThreadLogEntry,
    review: impl FnOnce(&ThreadEvent) -> Option<T>,
) -> (Option<ThreadLogEntry>, Option<T>) {
    let Some(mut event) = preview_tool_event(&entry.event, entry.seq) else {
        return (None, None);
    };
    let original = preview_payload(&mut event).and_then(|payload| {
        let content = payload.content_at == Some(entry.seq);
        let raw_input = payload.raw_input_at == Some(entry.seq);
        if !content && !raw_input {
            return None;
        }
        let original = review(&entry.event);
        if original.is_none() {
            if content {
                payload.content_at = None;
            }
            if raw_input {
                payload.raw_input_at = None;
            }
        }
        original
    });
    (Some(ThreadLogEntry { event, ..*entry }), original)
}

fn preview_payload(event: &mut ThreadEvent) -> Option<&mut ToolPayload> {
    match event {
        ThreadEvent::ToolCall(call) => Some(&mut call.payload),
        ThreadEvent::ToolCallUpdate(update) => Some(&mut update.payload),
        ThreadEvent::NativeSubagentEntry { item, .. } => match item {
            NativeSubagentItem::ToolCall(call) => Some(&mut call.payload),
            NativeSubagentItem::ToolCallUpdate(update) => Some(&mut update.payload),
            _ => None,
        },
        _ => None,
    }
}

fn review_json(event: &ThreadEvent) -> Option<String> {
    #[derive(Default)]
    struct Bounded(Vec<u8>);

    impl Write for Bounded {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if bytes.len() > REVIEW_BYTES as usize - self.0.len() {
                return Err(io::Error::other("tool entry exceeds the review limit"));
            }
            self.0.extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    let mut encoded = Bounded::default();
    serde_json::to_writer(&mut encoded, event).ok()?;
    String::from_utf8(encoded.0).ok()
}

fn preview_tool_event(event: &ThreadEvent, seq: Seq) -> Option<ThreadEvent> {
    match event {
        ThreadEvent::ToolCall(call) => preview_call(call, seq).map(ThreadEvent::ToolCall),
        ThreadEvent::ToolCallUpdate(update) => {
            preview_update(update, seq).map(ThreadEvent::ToolCallUpdate)
        }
        ThreadEvent::NativeSubagentEntry {
            id,
            item,
            owning_turn_start,
        } => {
            let item = match item {
                NativeSubagentItem::ToolCall(call) => {
                    preview_call(call, seq).map(NativeSubagentItem::ToolCall)
                }
                NativeSubagentItem::ToolCallUpdate(update) => {
                    preview_update(update, seq).map(NativeSubagentItem::ToolCallUpdate)
                }
                _ => None,
            }?;
            Some(ThreadEvent::NativeSubagentEntry {
                id: id.clone(),
                item,
                owning_turn_start: *owning_turn_start,
            })
        }
        _ => None,
    }
}

fn preview_call(call: &ToolCall, seq: Seq) -> Option<ToolCall> {
    let preview = preview_parts(
        Some(&call.content),
        &call.raw_input,
        &call.raw_output,
        call.payload,
        seq,
    )?;
    Some(ToolCall {
        content: preview.content.unwrap_or_default(),
        payload: preview.payload,
        id: call.id.clone(),
        title: call.title.clone(),
        kind: call.kind,
        status: call.status,
        progress: call.progress.clone(),
        locations: call.locations.clone(),
        raw_input: preview.raw_input,
        raw_output: preview.raw_output,
    })
}

fn preview_update(update: &ToolCallUpdate, seq: Seq) -> Option<ToolCallUpdate> {
    let preview = preview_parts(
        update.content.as_deref(),
        &update.raw_input,
        &update.raw_output,
        update.payload,
        seq,
    )?;
    Some(ToolCallUpdate {
        content: preview.content,
        payload: preview.payload,
        id: update.id.clone(),
        title: update.title.clone(),
        kind: update.kind,
        status: update.status,
        progress: update.progress.clone(),
        locations: update.locations.clone(),
        terminal_patch: update.terminal_patch.clone(),
        retention: None,
        raw_input: preview.raw_input,
        raw_output: preview.raw_output,
    })
}

struct InlineParts {
    content: Option<Vec<ToolCallContent>>,
    payload: ToolPayload,
    raw_input: Option<String>,
    raw_output: Option<String>,
}

fn preview_parts(
    content: Option<&[ToolCallContent]>,
    raw_input: &Option<String>,
    raw_output: &Option<String>,
    existing: ToolPayload,
    seq: Seq,
) -> Option<InlineParts> {
    let content_bytes = content.map_or(4, json_size);
    let input_bytes = raw_input.as_ref().map_or(4, json_size);
    let output_bytes = raw_output.as_ref().map_or(4, json_size);
    let original_bytes = content_bytes
        .saturating_add(input_bytes)
        .saturating_add(output_bytes)
        .saturating_add(4);
    if original_bytes <= TOOL_INLINE_BYTES {
        return None;
    }
    let mut available = TOOL_INLINE_BYTES - 256;
    let content_omitted = content.is_some() && content_bytes > available;
    if !content_omitted {
        available -= content_bytes;
    }
    let (raw_input, raw_input_bytes) = keep_raw(raw_input, input_bytes, &mut available);
    let (raw_output, raw_output_bytes) = keep_raw(raw_output, output_bytes, &mut available);
    let can_save = original_bytes <= REVIEW_BYTES as u64;
    let payload = ToolPayload {
        content_at: existing.content_at.or_else(|| {
            (can_save && content_omitted && content.is_some_and(reviewable_content)).then_some(seq)
        }),
        raw_input_at: existing.raw_input_at.or_else(|| {
            (can_save && raw_input_bytes.is_some() && existing.raw_input_bytes.is_none())
                .then_some(seq)
        }),
        raw_input_bytes: existing.raw_input_bytes.or(raw_input_bytes),
        raw_output_bytes: existing.raw_output_bytes.or(raw_output_bytes),
        edit_versions_omitted: existing.edit_versions_omitted,
    };
    // Keep an omitted field absent, and preserve an explicit empty result.
    let content = content.map(|items| {
        if content_omitted {
            let retained = 6
                + if raw_input.is_some() { input_bytes } else { 4 }
                + if raw_output.is_some() {
                    output_bytes
                } else {
                    4
                };
            vec![ToolCallContent::Truncated {
                original_bytes,
                omitted_bytes: original_bytes.checked_sub(retained),
            }]
        } else {
            items.to_vec()
        }
    });
    Some(InlineParts {
        content,
        payload,
        raw_input,
        raw_output,
    })
}

fn keep_raw(
    raw: &Option<String>,
    bytes: u64,
    available: &mut u64,
) -> (Option<String>, Option<u64>) {
    let Some(raw) = raw else {
        return (None, None);
    };
    if bytes > *available {
        return (None, Some(bytes));
    }
    *available -= bytes;
    (Some(raw.clone()), None)
}

pub(crate) fn retain_original(
    transaction: &Transaction<'_>,
    thread: &ThreadId,
    seq: Seq,
    event_json: &str,
    encoder: &mut Encoder,
) -> Result<(), StorageError> {
    let body = encoder.encode(event_json.as_bytes(), REVIEW_BYTES as usize);
    transaction
        .prepare_cached(
            "INSERT INTO tool_payloads (thread_id, seq, event_json, codec, decoded_bytes)
             VALUES (?1, ?2, ?3, ?4, ?5)",
        )?
        .execute(params![
            thread.as_str(),
            sqlite_integer("seq", seq.0)?,
            ToSqlOutput::Borrowed(body.data),
            body.codec,
            body.decoded_bytes,
        ])?;
    Ok(())
}

#[derive(Debug, Default)]
pub struct ToolReview {
    pub content: Option<Vec<ToolCallContent>>,
    pub raw_input: Option<String>,
}

impl Store {
    /// Fetches the structured content of a particular tool entry on demand.
    pub fn read_tool_content(
        &self,
        thread: &ThreadId,
        seq: Seq,
    ) -> Result<Option<Vec<ToolCallContent>>, StorageError> {
        Ok(self.read_tool_review(thread, seq)?.content)
    }

    pub fn read_tool_review(
        &self,
        thread: &ThreadId,
        seq: Seq,
    ) -> Result<ToolReview, StorageError> {
        Ok(self
            .read_tool_event(thread, seq)?
            .map(tool_review)
            .unwrap_or_default())
    }

    /// Check that a saved original belongs to the exact source whose preview is being reviewed.
    pub fn permission_original_matches(
        &self,
        thread: &ThreadId,
        entry: &ThreadLogEntry,
    ) -> Result<bool, StorageError> {
        Ok(match self.read_tool_event(thread, entry.seq)? {
            Some(original) => permission_original_matches(entry, &original),
            None => false,
        })
    }

    fn read_tool_event(
        &self,
        thread: &ThreadId,
        seq: Seq,
    ) -> Result<Option<ThreadEvent>, StorageError> {
        let mut statement = self.connection.prepare_cached(
            "SELECT CASE WHEN octet_length(event_json) <= ?3 THEN event_json END, codec, decoded_bytes
             FROM tool_payloads WHERE thread_id = ?1 AND seq = ?2
             UNION ALL
             SELECT CASE WHEN octet_length(event_json) <= ?3 THEN event_json END, codec, decoded_bytes
             FROM thread_log WHERE thread_id = ?1 AND seq = ?2
             AND NOT EXISTS (SELECT 1 FROM tool_payloads WHERE thread_id = ?1 AND seq = ?2)
             LIMIT 1",
        )?;
        let mut rows = statement.query(params![
            thread.as_str(),
            sqlite_integer("seq", seq.0)?,
            REVIEW_BYTES
        ])?;
        let Some(row) = rows.next()? else {
            return Ok(None);
        };
        let mut decoder = Decoder::default();
        let limit = REVIEW_BYTES as usize;
        let bytes = decoder.read(row, 0, limit, limit)?;
        Ok(bytes.and_then(|bytes| parse_event(bytes).ok()))
    }
}

/// Whether this preview names a retained original at its own sequence.
pub fn permission_original_required(entry: &ThreadLogEntry) -> bool {
    permission_payload(&entry.event).is_some_and(|(_, _, _, payload)| {
        payload.raw_input_at.is_some() || payload.content_at.is_some()
    })
}

pub fn permission_original_matches(entry: &ThreadLogEntry, original: &ThreadEvent) -> bool {
    let Some((owner, tool, update, payload)) = permission_payload(&entry.event) else {
        return false;
    };
    if permission_payload(original)
        .is_none_or(|(from, id, is_update, _)| (owner, tool, update) != (from, id, is_update))
    {
        return false;
    }
    let Some(restored) =
        (json_size(original) <= REVIEW_BYTES as u64).then(|| tool_review(original.clone()))
    else {
        return false;
    };
    payload.raw_input_at.is_none_or(|seq| {
        seq == entry.seq
            && restored
                .raw_input
                .as_ref()
                .is_some_and(|input| payload.raw_input_bytes == Some(json_size(input)))
    }) && payload
        .content_at
        .is_none_or(|seq| seq == entry.seq && restored.content.is_some())
}

fn permission_payload(
    event: &ThreadEvent,
) -> Option<(Option<&str>, &avcode_events::ToolCallId, bool, ToolPayload)> {
    match event {
        ThreadEvent::ToolCall(call) => Some((None, &call.id, false, call.payload)),
        ThreadEvent::ToolCallUpdate(update) => Some((None, &update.id, true, update.payload)),
        ThreadEvent::NativeSubagentEntry { id, item, .. } => match item {
            NativeSubagentItem::ToolCall(call) => Some((Some(id), &call.id, false, call.payload)),
            NativeSubagentItem::ToolCallUpdate(update) => {
                Some((Some(id), &update.id, true, update.payload))
            }
            _ => None,
        },
        _ => None,
    }
}

pub fn bounded_tool_review(event: ThreadEvent) -> ToolReview {
    if json_size(&event) <= REVIEW_BYTES as u64 {
        tool_review(event)
    } else {
        ToolReview::default()
    }
}

fn tool_review(event: ThreadEvent) -> ToolReview {
    let (content, raw_input, payload) = match event {
        ThreadEvent::ToolCall(call) => (Some(call.content), call.raw_input, call.payload),
        ThreadEvent::ToolCallUpdate(update) => (update.content, update.raw_input, update.payload),
        ThreadEvent::NativeSubagentEntry { item, .. } => match item {
            NativeSubagentItem::ToolCall(call) => {
                (Some(call.content), call.raw_input, call.payload)
            }
            NativeSubagentItem::ToolCallUpdate(update) => {
                (update.content, update.raw_input, update.payload)
            }
            _ => return ToolReview::default(),
        },
        _ => return ToolReview::default(),
    };
    ToolReview {
        content: content.filter(|items| reviewable_content(items)),
        raw_input: raw_input.filter(|_| payload.raw_input_bytes.is_none()),
    }
}

fn reviewable_content(items: &[ToolCallContent]) -> bool {
    !items.is_empty()
        && !items.iter().any(|item| {
            matches!(
                item,
                ToolCallContent::Truncated { .. } | ToolCallContent::Unknown
            )
        })
}

pub(crate) fn json_size(value: &(impl serde::Serialize + ?Sized)) -> u64 {
    #[derive(Default)]
    struct Counter(u64);

    impl Write for Counter {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0 = self.0.saturating_add(bytes.len() as u64);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    let mut size = Counter::default();
    if serde_json::to_writer(&mut size, value).is_err() {
        return u64::MAX;
    }
    size.0
}
