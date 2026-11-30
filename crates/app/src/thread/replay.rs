//! Reduces saved windows and missing ranges in the same sequence as live entries.

use std::collections::BTreeMap;

use avcode_events::{ReplayGap, Seq, ThreadEvent, ThreadLogEntry, ThreadLogPage};

use super::{Applied, Item, Thread};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HistoryNotice {
    Continued,
    Unreadable,
    Oversized(u64),
}

impl HistoryNotice {
    pub(crate) fn text(self) -> String {
        match self {
            Self::Continued => "This turn began in older history.".into(),
            Self::Unreadable => "Part of this thread’s history couldn’t be read.".into(),
            Self::Oversized(bytes) => {
                format!("A saved entry was too large to show ({bytes} bytes).")
            }
        }
    }
}

#[derive(Default)]
pub(crate) struct Window {
    entries: BTreeMap<Seq, Record>,
    leading_turn: Option<Seq>,
    pub(crate) trailing_turn: Option<Seq>,
}

pub(crate) enum Record {
    Entry(ThreadLogEntry),
    Gap(ReplayGap),
}

impl Window {
    pub(crate) fn prepend(&mut self, page: ThreadLogPage) {
        self.leading_turn = page.turn_started_before;
        self.entries.extend(
            page.gaps
                .into_iter()
                .map(|gap| (gap.first, Record::Gap(gap))),
        );
        self.entries.extend(
            page.entries
                .into_iter()
                .map(|entry| (entry.seq, Record::Entry(entry))),
        );
    }

    pub(crate) fn push(&mut self, entry: &ThreadLogEntry) {
        match &entry.event {
            event if event.opens_turn() => self.trailing_turn = Some(entry.seq),
            ThreadEvent::TurnEnd { .. } => self.trailing_turn = None,
            _ => {}
        }
        self.entries.insert(entry.seq, Record::Entry(entry.clone()));
    }

    pub(crate) fn store_gap(&mut self, gap: ReplayGap) {
        self.entries.insert(gap.first, Record::Gap(gap));
    }

    pub(crate) fn entries(self) -> impl Iterator<Item = Record> {
        self.entries.into_values()
    }

    pub(crate) fn replay(&self, thread: &mut Thread) {
        if let Some(first) = self.entries.keys().next()
            && *first > Seq::FIRST
        {
            thread.last_seq = Some(Seq(first.0 - 1));
        }
        if let Some(start) = self.leading_turn {
            thread.start_partial_turn(start);
        }
        for record in self.entries.values() {
            match record {
                Record::Entry(entry) => {
                    thread.apply(entry);
                }
                Record::Gap(gap) => {
                    thread.apply_gap(*gap);
                }
            }
        }
        thread.finish_window(self.trailing_turn);
    }
}

impl Thread {
    fn start_partial_turn(&mut self, start: Seq) {
        self.turn_start = Some(self.items.len());
        self.timeline.start_partial();
        self.history_notice(start, HistoryNotice::Continued);
    }

    pub(crate) fn finish_window(&mut self, open_after: Option<Seq>) {
        if let Some(start) = open_after {
            if !self.turn_running() {
                // The opening entry may have been too large to read.
                self.turn_start = Some(self.item_at_seq(start).unwrap_or(0));
                self.timeline.start_partial();
                log::debug!("turn opening at {start} is outside readable history");
            }
        } else if self.turn_running() {
            self.apply_timed(
                &ThreadEvent::TurnEnd {
                    stop_origin: None,
                    reason: avcode_events::StopReason::Completed,
                    detail: None,
                },
                0,
            );
        }
    }

    pub(crate) fn apply_gap(&mut self, gap: ReplayGap) -> bool {
        let expected = self.last_seq.map_or(Seq::FIRST, Seq::next);
        if gap.first > expected || gap.last < expected {
            return false;
        }
        self.last_seq = Some(gap.last);
        self.history_notice(expected, HistoryNotice::Unreadable);
        true
    }

    fn history_notice(&mut self, seq: Seq, notice: HistoryNotice) {
        self.answers.settle();
        if let Applied::Changed(index) = self.push(Item::HistoryNotice(notice)) {
            self.item_sequences.push(seq);
            self.timeline.update(index, &self.items, &self.native);
        }
    }

    pub(crate) fn item_seq(&self, item: usize) -> Option<Seq> {
        self.item_sequences.get(item).copied()
    }

    pub(crate) fn item_at_seq(&self, seq: Seq) -> Option<usize> {
        self.item_sequences
            .partition_point(|&item| item <= seq)
            .checked_sub(1)
    }
}
