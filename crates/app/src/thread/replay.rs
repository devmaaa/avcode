//! Reduces saved windows and missing ranges in the same sequence as live entries.

use std::{collections::VecDeque, io};

use avcode_events::{ReplayGap, Seq, ThreadEvent, ThreadLogEntry, ThreadLogPage};

use super::{Applied, Item, Thread};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HistoryNotice {
    Continued,
    Unreadable,
    Oversized(u64),
    Retried,
}

impl HistoryNotice {
    pub(crate) fn text(self) -> String {
        match self {
            Self::Continued => "This turn began in older history.".into(),
            Self::Unreadable => "Part of this thread’s history couldn’t be read.".into(),
            Self::Retried => "The harness withdrew its first answer and tried again.".into(),
            Self::Oversized(bytes) => {
                format!("A saved entry was too large to show ({bytes} bytes).")
            }
        }
    }
}

#[derive(Default)]
pub(crate) struct Window {
    entries: VecDeque<ThreadLogEntry>,
    gaps: VecDeque<ReplayGap>,
    leading_turn: Option<Seq>,
    pub(crate) trailing_turn: Option<Seq>,
}

pub(crate) enum Record<'a> {
    Entry(&'a ThreadLogEntry),
    Gap(ReplayGap),
}

impl Record<'_> {
    fn first(&self) -> Seq {
        match self {
            Self::Entry(entry) => entry.seq,
            Self::Gap(gap) => gap.first,
        }
    }
}

impl Window {
    /// Adds the next older page. The first page read is the newest, and
    /// whether a turn is still open after it comes from that page alone.
    pub(crate) fn prepend(&mut self, page: ThreadLogPage) {
        if self.is_empty() {
            self.trailing_turn = page.turn_open_after;
        }
        self.leading_turn = page.turn_started_before;
        // The engine returns disjoint backwards pages, ordered within each stream.
        for entry in page.entries.into_iter().rev() {
            self.entries.push_front(entry);
        }
        for gap in page.gaps.into_iter().rev() {
            self.gaps.push_front(gap);
        }
    }

    #[cfg(test)]
    pub(crate) fn push(&mut self, entry: &ThreadLogEntry) {
        match &entry.event {
            event if event.opens_turn() => self.trailing_turn = Some(entry.seq),
            ThreadEvent::TurnEnd { .. } => self.trailing_turn = None,
            _ => {}
        }
        self.entries.push_back(entry.clone());
    }

    /// Whether nothing was read into the window.
    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty() && self.gaps.is_empty()
    }

    pub(crate) fn entries(&self) -> impl Iterator<Item = Record<'_>> {
        records(self.entries.iter(), self.gaps.iter().copied())
    }

    pub(crate) fn replay(&self, thread: &mut Thread) {
        replay_records(
            thread,
            self.entries(),
            self.leading_turn,
            self.trailing_turn,
        );
    }
}

pub(crate) fn records<'a>(
    entries: impl Iterator<Item = &'a ThreadLogEntry>,
    gaps: impl Iterator<Item = ReplayGap> + 'a,
) -> impl Iterator<Item = Record<'a>> {
    let mut entries = entries.peekable();
    let mut gaps = gaps.peekable();
    std::iter::from_fn(move || {
        if gaps
            .peek()
            .is_some_and(|gap| entries.peek().is_none_or(|entry| gap.first < entry.seq))
        {
            gaps.next().map(Record::Gap)
        } else {
            entries.next().map(Record::Entry)
        }
    })
}

pub(crate) fn replay_records<'a>(
    thread: &mut Thread,
    entries: impl Iterator<Item = Record<'a>>,
    leading_turn: Option<Seq>,
    trailing_turn: Option<Seq>,
) -> usize {
    let mut entries = entries.peekable();
    if let Some(first) = entries.peek().map(Record::first)
        && first > Seq::FIRST
    {
        thread.last_seq = Some(Seq(first.0 - 1));
    }
    if let Some(start) = leading_turn {
        thread.start_partial_turn(start);
    }
    let mut reduced = 0;
    for record in entries {
        match record {
            Record::Entry(entry) => {
                thread.apply(entry);
            }
            Record::Gap(gap) => {
                thread.apply_gap(gap);
            }
        }
        reduced += 1;
    }
    thread.take_changed_text();
    thread.finish_window(trailing_turn);
    reduced
}

impl Thread {
    fn start_partial_turn(&mut self, start: Seq) {
        self.turns.open(None);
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
                    failure: None,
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
        self.permission_gap = Some(gap.last);
        self.history_notice(expected, HistoryNotice::Unreadable);
        true
    }

    fn history_notice(&mut self, seq: Seq, notice: HistoryNotice) {
        self.reset_at_history_notice();
        if let Applied::Changed(index) = self.push(Item::HistoryNotice(notice)) {
            self.note_openings(seq);
            self.timeline.update(index, &self.items, &self.native);
        }
    }

    pub(crate) fn item_seq(&self, item: usize) -> Option<Seq> {
        self.item_openings.get(item).map(|&(seq, _)| seq)
    }

    pub(crate) fn item_at_seq(&self, seq: Seq) -> Option<usize> {
        self.item_openings
            .partition_point(|&(opening, _)| opening <= seq)
            .checked_sub(1)
    }
}

pub(crate) fn encoded_size(value: &impl serde::Serialize) -> usize {
    #[derive(Default)]
    struct Count(usize);
    impl io::Write for Count {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0 += bytes.len();
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut count = Count::default();
    let _ = serde_json::to_writer(&mut count, value);
    count.0
}
