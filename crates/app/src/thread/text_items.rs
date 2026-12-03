//! Tracks the visible rows belonging to a harness's identified text item.

use std::collections::HashMap;

use avcode_events::ThreadEvent;

use super::{Applied, Item, Thread};

/// The rows whose text a batch changed, settled.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct ChangedText {
    /// Rows of the thread itself.
    pub(crate) root: Vec<usize>,
    /// Rows of native timelines, by subagent id, for those with any.
    pub(crate) native: Vec<(String, Vec<usize>)>,
}

#[derive(Debug, Default)]
pub(super) struct TextItems {
    active: Option<String>,
    new_item: bool,
    rows: HashMap<String, Vec<usize>>,
}

impl TextItems {
    pub(super) fn new_scope() -> Self {
        Self {
            new_item: true,
            ..Self::default()
        }
    }

    fn announce(&mut self, id: &str) {
        if self.active.as_deref() != Some(id) {
            self.active = Some(id.into());
            self.new_item = true;
        }
    }

    fn starts_row(&mut self) -> bool {
        std::mem::take(&mut self.new_item)
    }

    fn record(&mut self, index: usize) {
        if let Some(id) = &self.active {
            if let Some(rows) = self.rows.get_mut(id) {
                rows.push(index);
            } else {
                self.rows.insert(id.clone(), vec![index]);
            }
        }
    }
}

impl Thread {
    pub(super) fn reset_at_history_notice(&mut self) {
        self.answers.reset_at(self.items.len());
        if !self.turn_running() {
            self.message_items = TextItems::new_scope();
            self.thought_items = TextItems::new_scope();
        }
    }

    pub(super) fn apply_text(&mut self, event: &ThreadEvent) -> Option<Applied> {
        Some(match event {
            ThreadEvent::MessageChunk { text } => self.append_message(text),
            ThreadEvent::MessageItem { id } => self.announce_message(id),
            ThreadEvent::MessageCorrected {
                id,
                text,
                continued: false,
            } => self.correct_message(id, text),
            ThreadEvent::MessageCorrected {
                id,
                text,
                continued: true,
            } => self.append_message_correction(id, text),
            ThreadEvent::ModelRefusalRetried {
                retracted,
                continued,
            } => self.retract_messages(retracted, *continued),
            ThreadEvent::AnswerRetracted { id } => {
                self.retract_messages(std::slice::from_ref(id), true)
            }
            ThreadEvent::ThoughtChunk { text } => self.append_thought(text),
            ThreadEvent::ThoughtItem { id } => self.announce_thought(id),
            ThreadEvent::ThoughtCorrected {
                id,
                text,
                continued,
            } => self.correct_thought(id, text, *continued),
            _ => return None,
        })
    }

    fn announce_message(&mut self, id: &str) -> Applied {
        self.message_items.announce(id);
        Applied::Other
    }

    fn append_message(&mut self, text: &str) -> Applied {
        if !self.message_items.starts_row()
            && let Some(Item::Message { text: message }) = self.items.last()
        {
            let index = self.items.len() - 1;
            let filled = message.is_empty() && !text.is_empty();
            // An empty row filled after a boundary recorded behind it (a
            // native timeline settled in between): the reflow decides its
            // context, the same rule a later correction or a replay uses.
            let late = (filled && self.answers.resets_after(index))
                .then(|| self.answers.correction_head(index, &self.items));
            if let Some(Item::Message { text: message }) = self.items.last_mut() {
                message.push_str(text);
            }
            if let Some(head) = late {
                self.reflow_answers_from(head);
            } else if filled && self.reflow_from.is_none() {
                self.answers.record(index, &self.items);
            }
            return Applied::Changed(index);
        }
        let index = self.items.len();
        self.message_items.record(index);
        if !text.is_empty() {
            self.answers.record(index, &self.items);
        }
        self.turns.reply(index);
        self.push(Item::Message { text: text.into() })
    }

    fn correct_message(&mut self, id: &str, text: &str) -> Applied {
        let Some((first, head)) = self.replace_message(id, text) else {
            self.message_items.announce(id);
            return self.append_message(text);
        };
        self.reflow_answers_from(head);
        Applied::Changed(first)
    }

    /// Replaces the text of an item's rows: the first holds `text`, the
    /// others are emptied. Answers are not reflowed here.
    fn replace_message(&mut self, id: &str, text: &str) -> Option<(usize, usize)> {
        let (&first, rest) = self.message_items.rows.get(id)?.split_first()?;
        let head = self.answers.correction_head(first, &self.items);
        for &index in rest {
            if let Some(Item::Message { text }) = self.items.get_mut(index) {
                text.clear();
            }
            *self.revisions.entry(index).or_default() += 1;
        }
        if let Some(Item::Message { text: previous }) = self.items.get_mut(first) {
            let separator = previous.starts_with("\n\n") && !text.is_empty();
            previous.clear();
            if separator {
                previous.push_str("\n\n");
            }
            previous.push_str(text);
        }
        *self.revisions.entry(first).or_default() += 1;
        Some((first, head))
    }

    /// Marks the answers for reflowing from the earliest changed answer. The
    /// reflow runs once, when the changed rows are taken: a correction that
    /// arrives in many entries reflows once per batch, not per entry.
    fn reflow_answers_from(&mut self, head: usize) {
        self.reflow_from = Some(self.reflow_from.map_or(head, |from| from.min(head)));
    }

    fn append_message_correction(&mut self, id: &str, text: &str) -> Applied {
        let Some(&index) = self
            .message_items
            .rows
            .get(id)
            .and_then(|rows| rows.first())
        else {
            return Applied::Skipped;
        };
        let head = self.answers.correction_head(index, &self.items);
        if let Some(Item::Message { text: old }) = self.items.get_mut(index) {
            old.push_str(text);
        }
        self.reflow_answers_from(head);
        Applied::Changed(index)
    }

    /// Keeps withdrawn text in its own row and reflows the answers once from the
    /// earliest one. A long retraction arrives in several entries; only the
    /// first says that the harness tried again.
    fn retract_messages(&mut self, ids: &[String], continued: bool) -> Applied {
        let earliest = ids
            .iter()
            .filter_map(|id| {
                let rows = self.message_items.rows.remove(id)?;
                let head = self.answers.correction_head(*rows.first()?, &self.items);
                for index in rows {
                    if let Some(item @ Item::Message { .. }) = self.items.get_mut(index)
                        && let Item::Message { text } = item
                    {
                        *item = Item::WithdrawnMessage {
                            text: std::mem::take(text),
                        };
                        *self.revisions.entry(index).or_default() += 1;
                    }
                }
                Some(head)
            })
            .min();
        if let Some(head) = earliest {
            self.reflow_answers_from(head);
        }
        self.message_items.active = None;
        self.message_items.new_item = true;
        self.answers.reset_at(self.items.len());
        if continued {
            return earliest.map_or(Applied::Other, Applied::Changed);
        }
        self.push(Item::HistoryNotice(super::replay::HistoryNotice::Retried))
    }

    /// How many times row `index` had its text replaced rather than
    /// extended; a view keyed by it starts over on a replacement.
    pub(crate) fn text_revision(&self, index: usize) -> usize {
        self.revisions.get(&index).copied().unwrap_or_default()
    }

    /// Settles the text a batch changed, in this thread and in every
    /// native timeline it holds: each reflows its answers once if a
    /// correction asked for it, and gives the rows whose text changed since
    /// the last call. The one place a changed text is reflowed and handed
    /// on for drawing and Find.
    pub(crate) fn take_changed_text(&mut self) -> ChangedText {
        ChangedText {
            root: self.settle_text(),
            native: self.native.settle_text(),
        }
    }

    /// This timeline's own part of [`Self::take_changed_text`].
    pub(super) fn settle_text(&mut self) -> Vec<usize> {
        if let Some(from) = self.reflow_from.take() {
            self.answers
                .reflow(&self.items, from, |index, context_changed| {
                    self.changed_text.push(index);
                    if context_changed {
                        *self.revisions.entry(index).or_default() += 1;
                    }
                });
        }
        let mut changed = std::mem::take(&mut self.changed_text);
        changed.sort_unstable();
        changed.dedup();
        changed
    }

    fn announce_thought(&mut self, id: &str) -> Applied {
        self.thought_items.announce(id);
        Applied::Other
    }

    fn append_thought(&mut self, text: &str) -> Applied {
        if !self.thought_items.starts_row()
            && let Some(Item::Thought { text: thought }) = self.items.last_mut()
        {
            thought.push_str(text);
            return Applied::Changed(self.items.len() - 1);
        }
        self.thought_items.record(self.items.len());
        self.push(Item::Thought { text: text.into() })
    }

    fn correct_thought(&mut self, id: &str, text: &str, append: bool) -> Applied {
        let Some((&first, rest)) = self
            .thought_items
            .rows
            .get(id)
            .and_then(|rows| rows.split_first())
        else {
            self.thought_items.announce(id);
            return self.append_thought(text);
        };
        if !append {
            for &index in rest {
                if let Some(Item::Thought { text }) = self.items.get_mut(index) {
                    text.clear();
                    self.changed_text.push(index);
                }
                *self.revisions.entry(index).or_default() += 1;
            }
            *self.revisions.entry(first).or_default() += 1;
        }
        if let Some(Item::Thought { text: previous }) = self.items.get_mut(first) {
            if !append {
                previous.clear();
            }
            previous.push_str(text);
        }
        Applied::Changed(first)
    }
}
