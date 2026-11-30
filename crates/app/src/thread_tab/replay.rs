//! Tracks replay commands separately from the loaded thread copy.

use avcode_events::{Command, ReplayPage, RequestId, Seq, ThreadId, ThreadLogEntry, ThreadLogPage};
use gpui_kit::ListOffset;

use super::{Replay, ThreadTab};
use crate::thread::{
    Thread,
    replay::{Record, Window},
};

mod position;

const PAGE_ENTRIES: u32 = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PageKind {
    Newest,
    Older,
    CatchUp,
}

#[derive(Default)]
pub(crate) struct History {
    pending: Option<(RequestId, PageKind)>,
    older: Option<Seq>,
    archive: Option<Window>,
    recovery: Option<Recovery>,
    observed: Option<Seq>,
    lagged: bool,
    retry: Option<PageKind>,
}

struct Recovery {
    after: Option<Seq>,
    before: Option<Seq>,
    window: Window,
}

impl History {
    pub(crate) fn has_older(&self) -> bool {
        self.older.is_some()
    }

    pub(crate) fn partial(&self) -> bool {
        self.has_older() || self.recovery.is_some() || self.lagged
    }

    #[cfg(feature = "snapshots")]
    pub(crate) fn recovering(&self) -> bool {
        self.recovery.is_some() || self.lagged
    }

    #[cfg(feature = "snapshots")]
    pub(crate) fn pending_request(&self) -> Option<RequestId> {
        self.pending.map(|(request, _)| request)
    }

    pub(crate) fn waiting(&self) -> bool {
        self.pending.is_some()
    }

    pub(crate) fn retry(&self) -> Option<PageKind> {
        self.retry
    }

    pub(crate) fn lagged(&mut self) {
        self.lagged = true;
    }

    fn observe(&mut self, entry: &ThreadLogEntry, last: Option<Seq>) {
        self.observed = self.observed.max(Some(entry.seq));
        if entry.seq <= last.map_or(Seq::FIRST, Seq::next)
            && entry.seq > last.unwrap_or(Seq(0))
            && let Some(archive) = &mut self.archive
        {
            archive.push(entry);
        }
    }

    pub(crate) fn recover(&self, last: Option<Seq>) -> bool {
        self.pending.is_none() && self.retry.is_none() && !self.is_current(last)
    }

    pub(crate) fn is_current(&self, last: Option<Seq>) -> bool {
        self.recovery.is_none() && !self.lagged && self.observed <= last
    }

    fn request(
        &mut self,
        thread: ThreadId,
        request: RequestId,
        kind: PageKind,
        last: Option<Seq>,
    ) -> Option<Command> {
        if self.pending.is_some() {
            return None;
        }
        let (after, before) = match kind {
            PageKind::Newest => (None, None),
            PageKind::Older => (None, Some(self.older?)),
            PageKind::CatchUp => {
                if self.recovery.is_none() {
                    self.lagged = false;
                }
                let recovery = self.recovery.get_or_insert_with(|| Recovery {
                    after: last,
                    before: None,
                    window: Window::default(),
                });
                (recovery.after, recovery.before)
            }
        };
        self.pending = Some((request, kind));
        self.retry = None;
        Some(Command::ReplayThread {
            thread,
            after,
            page: Some(ReplayPage {
                before,
                limit: PAGE_ENTRIES,
            }),
            request: Some(request),
        })
    }

    fn complete(&mut self, request: Option<RequestId>) -> Option<PageKind> {
        let (pending, kind) = self.pending?;
        if Some(pending) != request {
            return None;
        }
        self.pending = None;
        Some(kind)
    }

    pub(super) fn disconnect(&mut self) {
        self.lagged |= self.recovery.is_some();
        self.pending = None;
        self.recovery = None;
        self.retry = None;
    }
}

impl ThreadTab {
    pub(crate) fn prepare_page(&mut self, request: RequestId, kind: PageKind) -> Option<Command> {
        if self.engine_gone {
            return None;
        }
        let command = self.history.request(
            self.info.id.clone(),
            request,
            kind,
            self.copy.borrow().last_seq(),
        )?;
        if kind == PageKind::Newest {
            self.replay = Replay::Waiting;
        }
        Some(command)
    }

    pub(crate) fn reject_page(&mut self, request: RequestId) -> bool {
        let Some(kind) = self.history.complete(Some(request)) else {
            return false;
        };
        self.history.retry = Some(kind);
        if kind == PageKind::Newest {
            self.replay = Replay::Failed;
        }
        true
    }

    pub(crate) fn receive_page(
        &mut self,
        request: Option<RequestId>,
        page: ThreadLogPage,
        mut send: impl FnMut(Command),
    ) -> bool {
        match self.history.complete(request) {
            Some(PageKind::Newest) => {
                let mut archive = Window::default();
                archive.trailing_turn = page.turn_open_after;
                self.history.archive = Some(archive);
                self.load_history(page);
                self.replay = Replay::Ready;
            }
            Some(PageKind::Older) => self.load_history(page),
            Some(PageKind::CatchUp) => self.recover_entries(page, &mut send),
            None => return false,
        }
        true
    }

    pub(crate) fn apply_live(
        &mut self,
        entry: &ThreadLogEntry,
        send: impl FnOnce(Command),
    ) -> bool {
        let last = self.copy.borrow().last_seq();
        if self.replay != Replay::Ready {
            self.history.observed = self.history.observed.max(Some(entry.seq));
            return false;
        }
        self.history.observe(entry, last);
        self.apply_entry(entry, send)
    }

    fn load_history(&mut self, page: ThreadLogPage) {
        self.history.older = page.older_before;
        let Some(archive) = &mut self.history.archive else {
            return;
        };
        archive.prepend(page);
        let mut copy = Thread::new(self.info.id.clone());
        archive.replay(&mut copy);
        if self.history.older.is_none() {
            self.history.archive = None;
        }
        self.replace_copy(copy);
    }

    fn recover_entries(&mut self, page: ThreadLogPage, send: &mut impl FnMut(Command)) {
        let Some(recovery) = &mut self.history.recovery else {
            return;
        };
        if recovery.before.is_none() && !page.entries.is_empty() {
            recovery.window.trailing_turn = page.turn_open_after;
        }
        recovery.before = page.older_before;
        recovery.window.prepend(page);
        if recovery.before.is_some() {
            return;
        }
        let Some(recovery) = self.history.recovery.take() else {
            return;
        };
        let trailing_turn = recovery.window.trailing_turn;
        let mut last = None;
        for record in recovery.window.entries() {
            match record {
                Record::Entry(entry) => {
                    last = Some(entry.seq);
                    self.apply_live(&entry, &mut *send);
                }
                Record::Gap(gap) => {
                    last = Some(gap.last);
                    if self.copy.borrow_mut().apply_gap(gap)
                        && let Some(archive) = &mut self.history.archive
                    {
                        archive.store_gap(gap);
                    }
                }
            }
        }
        if last.is_some() && last == self.copy.borrow().last_seq() {
            let mut copy = self.copy.borrow_mut();
            let ended = trailing_turn.is_none() && copy.turn_running();
            copy.finish_window(trailing_turn);
            if ended {
                self.stop.end();
                self.opening = false;
                self.conversation.decision_shown = None;
                self.dirty.extend(copy.timeline.rows());
            }
            if let Some(archive) = &mut self.history.archive {
                archive.trailing_turn = trailing_turn;
            }
        }
    }

    fn replace_copy(&mut self, copy: Thread) {
        let anchor = self.anchor();
        let tail = self.list.is_following_tail();
        let previous = self.copy.replace(copy);
        let copy = self.copy.borrow();
        self.list.reset(copy.timeline.rows().len());
        position::restore(&copy, &self.list, anchor, tail);
        if let Some(open) = &mut self.native
            && let Some(offset) =
                position::move_offset(&copy, position::identify(&previous, open.parent_scroll))
        {
            open.parent_scroll = offset;
        }
        self.dirty.clear();
        position::remap(&previous, &copy, &mut self.conversation, &self.expanded);
        self.recall = Default::default();
    }

    pub(crate) fn anchor(&self) -> Option<(Seq, ListOffset)> {
        position::anchor(&self.copy.borrow(), &self.list)
    }

    pub(crate) fn saved_reading_position(&self) -> Option<(Seq, ListOffset)> {
        let copy = self.copy.borrow();
        if let Some(open) = &self.native {
            return (!open.followed_parent)
                .then(|| position::identify(&copy, open.parent_scroll))
                .flatten();
        }
        (!self.list.is_following_tail())
            .then(|| self.anchor())
            .flatten()
    }

    pub(crate) fn restore_reading_position(&self, anchor: (Seq, ListOffset)) -> bool {
        let Some(offset) = position::move_offset(&self.copy.borrow(), Some(anchor)) else {
            return false;
        };
        self.list.pause_following_tail();
        self.list.scroll_to(offset);
        true
    }
}
