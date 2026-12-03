//! The bounded source of a thread copy.

use std::{collections::VecDeque, sync::Arc};

use avcode_events::{ReplayGap, Seq, ThreadEvent, ThreadLogEntry, ThreadLogPage};

use crate::thread::{
    Thread,
    replay::{Record, encoded_size, records, replay_records},
};

/// An ordinary request is 128 entries and up to 1 MiB. Reserve room for
/// the page being added and at least its neighboring page.
pub(crate) const WINDOW_ENTRIES: usize = 384;
pub(crate) const WINDOW_BYTES: usize = 4 * 1024 * 1024;
const LIVE_PAGE_ENTRIES: usize = 64;
const LIVE_PAGE_BYTES: usize = 512 * 1024;

#[derive(Clone, Default)]
pub(super) struct HistoryWindow {
    pages: VecDeque<Arc<Page>>,
    live: Page,
    size: Size,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Size {
    pub(crate) entries: usize,
    pub(crate) bytes: usize,
}

#[derive(Clone, Default)]
struct Page {
    log: ThreadLogPage,
    size: Size,
}

impl HistoryWindow {
    pub(super) fn size(&self) -> Size {
        self.size
    }

    pub(super) fn first(&self) -> Option<Seq> {
        self.pages
            .front()
            .map_or_else(|| first(&self.live.log), |page| first(&page.log))
    }

    pub(super) fn last(&self) -> Option<Seq> {
        last(&self.live.log).or_else(|| self.pages.back().and_then(|page| last(&page.log)))
    }

    pub(super) fn add(&mut self, log: ThreadLogPage, older: bool) {
        if first(&log).is_none() {
            return;
        }
        self.seal_live();
        let page = Page::new(log);
        self.size.add(page.size);
        if older {
            self.pages.push_front(Arc::new(page));
        } else {
            self.pages.push_back(Arc::new(page));
        }
    }

    pub(super) fn push(&mut self, entry: &ThreadLogEntry, bytes: usize) {
        if self.live.size.entries >= LIVE_PAGE_ENTRIES
            || (!self.live.log.entries.is_empty() && self.live.size.bytes + bytes > LIVE_PAGE_BYTES)
        {
            self.seal_live();
        }
        if first(&self.live.log).is_none() {
            self.live.log.turn_started_before = self.open_turn();
        }
        match &entry.event {
            event if event.opens_turn() => self.live.log.turn_open_after = Some(entry.seq),
            ThreadEvent::TurnEnd { .. } => self.live.log.turn_open_after = None,
            _ if first(&self.live.log).is_none() => {
                self.live.log.turn_open_after = self.live.log.turn_started_before;
            }
            _ => {}
        }
        self.live.log.entries.push(entry.clone());
        let size = Size { entries: 1, bytes };
        self.live.size.add(size);
        self.size.add(size);
    }

    pub(super) fn gap(&mut self, gap: ReplayGap) {
        if first(&self.live.log).is_none() {
            self.live.log.turn_started_before = self.open_turn();
            self.live.log.turn_open_after = self.live.log.turn_started_before;
        }
        self.live.log.gaps.push(gap);
        let size = Size {
            entries: 0,
            bytes: encoded_size(&gap),
        };
        self.live.size.add(size);
        self.size.add(size);
    }

    pub(super) fn set_open_turn(&mut self, open: Option<Seq>) {
        if first(&self.live.log).is_some() {
            self.live.log.turn_open_after = open;
        } else if let Some(page) = self.pages.back_mut() {
            Arc::make_mut(page).log.turn_open_after = open;
        }
    }

    pub(super) fn over_budget(&self) -> bool {
        self.size.entries > WINDOW_ENTRIES || self.size.bytes > WINDOW_BYTES
    }

    pub(super) fn would_overflow(&self, bytes: usize) -> bool {
        self.size.entries >= WINDOW_ENTRIES || self.size.bytes + bytes > WINDOW_BYTES
    }

    pub(super) fn trim(&mut self, drop_newest: bool) {
        while self.over_budget() && !self.pages.is_empty() {
            let page = if drop_newest {
                self.pages.pop_back()
            } else {
                self.pages.pop_front()
            };
            if let Some(page) = page {
                self.size.entries -= page.size.entries;
                self.size.bytes -= page.size.bytes;
            }
        }
    }

    pub(super) fn keep_tail(&mut self) {
        self.seal_live();
        while self.pages.len() > 1 {
            if let Some(page) = self.pages.pop_front() {
                self.size.entries -= page.size.entries;
                self.size.bytes -= page.size.bytes;
            }
        }
    }

    pub(super) fn has_sealed_prefix(&self) -> bool {
        self.pages.len() + usize::from(first(&self.live.log).is_some()) > 1
    }

    pub(super) fn project(&self, thread: &mut Thread) -> usize {
        let leading = self.logs().next().and_then(|page| page.turn_started_before);
        replay_records(thread, self.entries(), leading, self.open_turn())
    }

    pub(super) fn entries(&self) -> impl Iterator<Item = Record<'_>> {
        self.logs()
            .flat_map(|page| records(page.entries.iter(), page.gaps.iter().copied()))
    }

    #[cfg(feature = "snapshots")]
    pub(super) fn snapshot_entries(&self) -> Vec<ThreadLogEntry> {
        self.logs()
            .flat_map(|page| page.entries.iter().cloned())
            .collect()
    }

    fn logs(&self) -> impl Iterator<Item = &ThreadLogPage> {
        self.pages
            .iter()
            .map(|page| &page.log)
            .chain(first(&self.live.log).map(|_| &self.live.log))
    }

    pub(super) fn open_turn(&self) -> Option<Seq> {
        if first(&self.live.log).is_some() {
            self.live.log.turn_open_after
        } else {
            self.pages.back().and_then(|page| page.log.turn_open_after)
        }
    }

    fn seal_live(&mut self) {
        if first(&self.live.log).is_some() {
            self.pages
                .push_back(Arc::new(std::mem::take(&mut self.live)));
        }
    }
}

impl Size {
    pub(crate) fn add(&mut self, other: Self) {
        self.entries += other.entries;
        self.bytes += other.bytes;
    }
}

impl Page {
    fn new(log: ThreadLogPage) -> Self {
        let size = Size {
            entries: log.entries.len(),
            bytes: log.entries.iter().map(encoded_size).sum::<usize>()
                + log.gaps.iter().map(encoded_size).sum::<usize>(),
        };
        Self { log, size }
    }
}

fn first(page: &ThreadLogPage) -> Option<Seq> {
    match (page.entries.first(), page.gaps.first()) {
        (Some(entry), Some(gap)) => Some(entry.seq.min(gap.first)),
        (Some(entry), None) => Some(entry.seq),
        (None, gap) => gap.map(|gap| gap.first),
    }
}

fn last(page: &ThreadLogPage) -> Option<Seq> {
    page.entries
        .last()
        .map(|entry| entry.seq)
        .max(page.gaps.last().map(|gap| gap.last))
}

#[cfg(test)]
mod tests;
