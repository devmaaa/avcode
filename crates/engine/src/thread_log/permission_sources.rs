//! Bounded addresses of the committed entries needed to show a permission.

use super::super::retained_output::tool_update;
use avcode_events::{NativeSubagentItem, Seq, ThreadEvent, ToolCallUpdate, ToolStatus};

const MAX_PLAN_CHUNKS: usize = 64;

#[derive(Clone, Default)]
pub(super) struct Sources {
    opening: Option<Seq>,
    fields: Fields,
    early: Fields,
    chunks: Vec<Seq>,
    lost_chunks: bool,
    finished: bool,
    pub(super) delegation: Option<Seq>,
    pub(super) linked: Option<Seq>,
    pub(super) changed: Option<Seq>,
    pub(super) mode: Option<Seq>,
}

#[derive(Clone, Default)]
struct Fields {
    title: Option<Seq>,
    kind: Option<Seq>,
    content: Option<Seq>,
    locations: Option<Seq>,
    input: Option<Seq>,
    status: Option<Seq>,
}

impl Sources {
    pub(super) fn open(&mut self, seq: Seq, status: ToolStatus) {
        if self.opening.replace(seq).is_some() {
            self.early = Fields::default();
        }
        self.fields = Fields::default();
        self.chunks.clear();
        self.lost_chunks = false;
        self.finished = status.is_finished() || self.early.status.is_some();
    }

    pub(super) fn update(&mut self, seq: Seq, update: &ToolCallUpdate) {
        let fields = if self.opening.is_some() {
            &mut self.fields
        } else {
            &mut self.early
        };
        if update.title.is_some() {
            fields.title = Some(seq);
        }
        if update.kind.is_some() {
            fields.kind = Some(seq);
        }
        if update.content.is_some() {
            fields.content = Some(seq);
            self.chunks.clear();
            self.lost_chunks = false;
        }
        if update.locations.is_some() {
            fields.locations = Some(seq);
        }
        if update.raw_input.is_some() || update.payload.raw_input_bytes.is_some() {
            fields.input = Some(seq);
        }
        if update.status.is_some_and(ToolStatus::is_finished) && fields.status.is_none() {
            fields.status = Some(seq);
            self.finished |= self.opening.is_some();
        }
    }

    pub(super) fn plan(&mut self, seq: Seq) {
        if self.opening.is_none() || self.finished {
            return;
        }
        if self.chunks.len() == MAX_PLAN_CHUNKS {
            self.lost_chunks = true;
        } else {
            self.chunks.push(seq);
        }
    }

    pub(super) fn complete(&self) -> bool {
        self.opening.is_some() && !self.lost_chunks
    }

    pub(super) fn addresses(&self) -> Vec<Seq> {
        let mut addresses: Vec<_> = [
            self.opening,
            self.delegation,
            self.linked,
            self.changed,
            self.mode,
            self.fields.title,
            self.fields.kind,
            self.fields.content,
            self.fields.locations,
            self.fields.input,
            self.fields.status,
            self.early.title,
            self.early.kind,
            self.early.content,
            self.early.locations,
            self.early.input,
            self.early.status,
        ]
        .into_iter()
        .flatten()
        .chain(self.chunks.iter().copied())
        .collect();
        addresses.sort_unstable();
        addresses.dedup();
        addresses
    }
}

pub(super) fn changes_action(event: &ThreadEvent) -> bool {
    use avcode_events::ToolCallContent;
    if matches!(
        event,
        ThreadEvent::ToolCall(_)
            | ThreadEvent::NativeSubagentEntry {
                item: NativeSubagentItem::ToolCall(_),
                ..
            }
    ) {
        return true;
    }
    tool_update(event).is_some_and(|(_, update)| {
        update.kind.is_some()
            || update.raw_input.is_some()
            || update.payload.raw_input_bytes.is_some()
            || update.locations.is_some()
            || update.content.as_ref().is_some_and(|parts| {
                parts.is_empty()
                    || parts.iter().any(|part| {
                        matches!(
                            part,
                            ToolCallContent::Diff(_)
                                | ToolCallContent::BinaryDiff { .. }
                                | ToolCallContent::Unknown
                                | ToolCallContent::Truncated { .. }
                        )
                    })
            })
    })
}
