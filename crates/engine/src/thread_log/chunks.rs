//! Keeps saved text chunks and their addresses within the replay entry budget.

use avcode_events::{NativeSubagentItem, ThreadEvent};

// Leave room for event tags, sequence, timestamp and JSON punctuation.
const TEXT_BYTES: usize = avcode_storage::MAX_REPLAY_ENTRY_BYTES as usize - 256;
const MAX_ADDRESS_BYTES: usize = 24 * 1024;

pub(super) fn split(event: ThreadEvent, mut emit: impl FnMut(ThreadEvent)) {
    if let ThreadEvent::NativeSubagentEntry {
        id,
        item,
        owning_turn_start,
    } = event
    {
        if !valid_address(&id) {
            return;
        }
        if matches!(item, NativeSubagentItem::Unknown) {
            emit(ThreadEvent::NativeSubagentEntry {
                id,
                item,
                owning_turn_start,
            });
            return;
        }
        split_activity(item.into(), TEXT_BYTES - encoded_bytes(&id), |event| {
            if let Some(item) = NativeSubagentItem::from_event(event) {
                emit(ThreadEvent::NativeSubagentEntry {
                    id: id.clone(),
                    item,
                    owning_turn_start,
                });
            }
        });
    } else {
        split_activity(event, TEXT_BYTES, emit);
    }
}

fn split_activity(event: ThreadEvent, budget: usize, mut emit: impl FnMut(ThreadEvent)) {
    let address = match &event {
        ThreadEvent::MessageItem { id }
        | ThreadEvent::MessageCorrected { id, .. }
        | ThreadEvent::AnswerRetracted { id }
        | ThreadEvent::ThoughtItem { id }
        | ThreadEvent::ThoughtCorrected { id, .. }
        | ThreadEvent::Subagent { id, .. }
        | ThreadEvent::NativeTimelineGap { id, .. } => Some(id.as_str()),
        ThreadEvent::ToolCall(call) => Some(call.id.0.as_str()),
        ThreadEvent::ToolCallUpdate(update) => Some(update.id.0.as_str()),
        ThreadEvent::ProposedPlanChunk { id, .. } => Some(id.0.as_str()),
        _ => None,
    };
    let budget = match address {
        Some(id) if valid_address(id) => budget - encoded_bytes(id),
        Some(_) => return,
        None => budget,
    };
    match event {
        ThreadEvent::MessageChunk { text } => {
            split_text(text, budget, |text| {
                emit(ThreadEvent::MessageChunk { text });
            });
        }
        ThreadEvent::ThoughtChunk { text } => {
            split_text(text, budget, |text| {
                emit(ThreadEvent::ThoughtChunk { text });
            });
        }
        ThreadEvent::MessageCorrected {
            id,
            text,
            mut continued,
        } => {
            split_text(text, budget, |text| {
                emit(ThreadEvent::MessageCorrected {
                    id: id.clone(),
                    text,
                    continued,
                });
                continued = true;
            });
        }
        ThreadEvent::ThoughtCorrected {
            id,
            text,
            mut continued,
        } => {
            split_text(text, budget, |text| {
                emit(ThreadEvent::ThoughtCorrected {
                    id: id.clone(),
                    text,
                    continued,
                });
                continued = true;
            });
        }
        ThreadEvent::ProposedPlanChunk { id, text } => {
            split_text(text, budget, |text| {
                emit(ThreadEvent::ProposedPlanChunk {
                    id: id.clone(),
                    text,
                });
            });
        }
        ThreadEvent::ModelRefusalRetried {
            retracted,
            continued,
        } => {
            split_retraction(retracted, continued, budget, emit);
        }
        event => emit(event),
    }
}

fn split_retraction(
    ids: Vec<String>,
    mut continued: bool,
    budget: usize,
    mut emit: impl FnMut(ThreadEvent),
) {
    let mut batch = Vec::new();
    let mut bytes = 0;
    for id in ids.into_iter().filter(|id| valid_address(id)) {
        let next = encoded_bytes(&id) + 3; // Quotes and a comma.
        if bytes + next > budget {
            emit(ThreadEvent::ModelRefusalRetried {
                retracted: std::mem::take(&mut batch),
                continued,
            });
            continued = true;
            bytes = 0;
        }
        bytes += next;
        batch.push(id);
    }
    emit(ThreadEvent::ModelRefusalRetried {
        retracted: batch,
        continued,
    });
}

fn valid_address(id: &str) -> bool {
    if id.len() <= MAX_ADDRESS_BYTES && encoded_bytes(id) <= MAX_ADDRESS_BYTES {
        true
    } else {
        log::warn!("discarded a thread event with an oversized identifier");
        false
    }
}

fn split_text(text: String, budget: usize, mut emit: impl FnMut(String)) {
    if text.len() <= budget / 6 {
        emit(text);
        return;
    }
    let mut start = 0;
    let mut bytes = 0;
    for (index, character) in text.char_indices() {
        let next = encoded_width(character);
        if bytes + next > budget {
            emit(text[start..index].to_owned());
            start = index;
            bytes = 0;
        }
        bytes += next;
    }
    if start == 0 {
        emit(text);
    } else {
        emit(text[start..].to_owned());
    }
}

fn encoded_bytes(text: &str) -> usize {
    text.chars().map(encoded_width).sum()
}

fn encoded_width(character: char) -> usize {
    match character {
        '"' | '\\' | '\n' | '\r' | '\t' | '\u{8}' | '\u{c}' => 2,
        '\u{0}'..='\u{1f}' => 6,
        character => character.len_utf8(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bad_address_cannot_amplify_a_correction_and_a_valid_one_round_trips() {
        let mut events = Vec::new();
        let text = "\u{1}🦀".repeat(30_000);
        for (id, valid) in [
            ("a".repeat(TEXT_BYTES), false),
            ("\u{1}".repeat(1024), true),
        ] {
            split(
                ThreadEvent::MessageCorrected {
                    id,
                    text: text.clone(),
                    continued: false,
                },
                |event| events.push(event),
            );
            if !valid {
                assert!(events.is_empty());
            }
        }
        assert!(events.len() > 1);
        let mut reconstructed = String::new();
        for (index, event) in events.into_iter().enumerate() {
            assert!(serde_json::to_string(&event).unwrap().len() < TEXT_BYTES + 256);
            let ThreadEvent::MessageCorrected {
                text, continued, ..
            } = event
            else {
                panic!("expected a correction");
            };
            assert_eq!(continued, index > 0);
            reconstructed.push_str(&text);
        }
        assert_eq!(reconstructed, text);
    }
}
