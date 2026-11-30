//! Inline budget for tool call content and raw harness payloads.

use std::borrow::Cow;
use std::io::{self, Write};

use avcode_events::{NativeSubagentItem, ThreadEvent, ToolCall, ToolCallContent, ToolCallUpdate};

/// Maximum encoded bytes of content, raw input and raw output in one tool event.
pub const TOOL_INLINE_BYTES: u64 = 64 * 1024;

pub fn bound_tool_payload(event: &ThreadEvent) -> Cow<'_, ThreadEvent> {
    let bounded = match event {
        ThreadEvent::ToolCall(call) => bounded_call(call).map(ThreadEvent::ToolCall),
        ThreadEvent::ToolCallUpdate(update) => {
            bounded_update(update).map(ThreadEvent::ToolCallUpdate)
        }
        ThreadEvent::NativeSubagentEntry {
            id,
            item,
            owning_turn_start,
        } => {
            let item = match item {
                NativeSubagentItem::ToolCall(call) => {
                    bounded_call(call).map(NativeSubagentItem::ToolCall)
                }
                NativeSubagentItem::ToolCallUpdate(update) => {
                    bounded_update(update).map(NativeSubagentItem::ToolCallUpdate)
                }
                _ => None,
            };
            item.map(|item| ThreadEvent::NativeSubagentEntry {
                owning_turn_start: *owning_turn_start,
                id: id.clone(),
                item,
            })
        }
        _ => None,
    };
    bounded.map_or(Cow::Borrowed(event), Cow::Owned)
}

fn bounded_call(call: &ToolCall) -> Option<ToolCall> {
    Some(ToolCall {
        content: bounded_content(
            Some(call.content.as_slice()),
            &call.raw_input,
            &call.raw_output,
        )?,
        id: call.id.clone(),
        title: call.title.clone(),
        kind: call.kind,
        status: call.status,
        locations: call.locations.clone(),
        raw_input: None,
        raw_output: None,
    })
}

fn bounded_update(update: &ToolCallUpdate) -> Option<ToolCallUpdate> {
    Some(ToolCallUpdate {
        content: Some(bounded_content(
            update.content.as_deref(),
            &update.raw_input,
            &update.raw_output,
        )?),
        id: update.id.clone(),
        title: update.title.clone(),
        kind: update.kind,
        status: update.status,
        locations: update.locations.clone(),
        raw_input: None,
        raw_output: None,
    })
}

fn bounded_content(
    content: Option<&[ToolCallContent]>,
    raw_input: &Option<String>,
    raw_output: &Option<String>,
) -> Option<Vec<ToolCallContent>> {
    let original_bytes = json_size(&(content, raw_input, raw_output));
    if original_bytes <= TOOL_INLINE_BYTES {
        return None;
    }
    // Keep a complete small result if only the raw payload pushed it over.
    // A partial diff would imply changes outside the text we actually have.
    let mut kept = content
        .filter(|content| json_size(content) <= TOOL_INLINE_BYTES - 128)
        .map(<[_]>::to_vec)
        .unwrap_or_default();
    let retained_bytes = json_size(&(&kept, Option::<&str>::None, Option::<&str>::None));
    kept.push(ToolCallContent::Truncated {
        original_bytes,
        omitted_bytes: original_bytes.checked_sub(retained_bytes),
    });
    Some(kept)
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
