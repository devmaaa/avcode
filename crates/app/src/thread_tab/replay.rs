//! Tracks replay commands separately from the loaded thread copy.

use avcode_events::{Command, ReplayPage, RequestId, Seq, ThreadId, ThreadLogEntry, ThreadLogPage};
use gpui_kit::ListOffset;

use super::{Replay, ThreadTab};
use crate::thread::{
    Thread,
    replay::{Record, encoded_size},
};

mod position;
mod prepared;
mod window;
pub(crate) use prepared::{Preparation, Prepared};
use window::HistoryWindow;
pub(crate) use window::Size;
#[cfg(feature = "snapshots")]
pub(crate) use window::{WINDOW_BYTES, WINDOW_ENTRIES};

const PAGE_ENTRIES: u32 = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PageKind {
    Newest,
    Older,
    Newer,
    Around(Seq),
    Latest,
    CatchUp,
}

#[derive(Default)]
pub(crate) struct History {
    pending: Option<(RequestId, PageKind)>,
    older: Option<Seq>,
    archive: HistoryWindow,
    reading: Option<Reading>,
    recovery: Option<Recovery>,
    observed: Option<Seq>,
    lagged: bool,
    retry: Option<PageKind>,
    loaded_older: bool,
    #[cfg(feature = "snapshots")]
    reduced: usize,
    #[cfg(feature = "snapshots")]
    max_main_step: std::time::Duration,
}

struct Reading {
    archive: HistoryWindow,
    copy: std::rc::Rc<std::cell::RefCell<Thread>>,
}

struct Recovery {
    after: Option<Seq>,
    before: Option<Seq>,
    window: HistoryWindow,
}

impl History {
    pub(crate) fn has_older(&self) -> bool {
        self.older.is_some()
    }

    pub(crate) fn partial(&self) -> bool {
        self.has_older() || self.reading.is_some() || self.recovery.is_some() || self.lagged
    }

    pub(crate) fn has_newer(&self) -> bool {
        self.reading
            .as_ref()
            .is_some_and(|reading| reading.archive.last() < self.archive.last())
    }

    pub(crate) fn detached(&self) -> bool {
        self.reading.is_some()
    }

    pub(crate) fn needs_latest(&self) -> bool {
        self.detached() || self.loaded_older
    }

    pub(crate) fn cancel_read_request(&mut self) {
        if matches!(
            self.pending,
            Some((_, PageKind::Older | PageKind::Newer | PageKind::Around(_)))
        ) {
            self.pending = None;
        }
    }

    pub(crate) fn live_has_older(&self) -> bool {
        if self.detached() {
            self.archive.first().is_some_and(|first| first > Seq::FIRST)
        } else {
            self.has_older()
        }
    }

    pub(crate) fn held(&self) -> Size {
        let mut size = self.archive.size();
        if let Some(reading) = &self.reading {
            size.add(reading.archive.size());
        }
        if let Some(recovery) = &self.recovery {
            size.add(recovery.window.size());
        }
        size
    }

    pub(crate) fn contains_shown(&self, seq: Seq) -> bool {
        let window = self.history_window();
        window.first().is_some_and(|first| seq >= first)
            && window.last().is_some_and(|last| seq <= last)
    }

    pub(crate) fn needs_room_after(&self, seq: Seq) -> bool {
        self.has_newer() && self.history_window().last() == Some(seq)
    }

    fn history_window(&self) -> &HistoryWindow {
        self.reading
            .as_ref()
            .map_or(&self.archive, |reading| &reading.archive)
    }

    #[cfg(feature = "snapshots")]
    pub(crate) fn reduced(&self) -> usize {
        self.reduced
    }

    #[cfg(feature = "snapshots")]
    pub(crate) fn max_main_step(&self) -> std::time::Duration {
        self.max_main_step
    }

    #[cfg(feature = "snapshots")]
    pub(crate) fn note_main_step(&mut self, elapsed: std::time::Duration) {
        self.max_main_step = self.max_main_step.max(elapsed);
    }

    fn note_reduced(&mut self, _reduced: usize) {
        #[cfg(feature = "snapshots")]
        {
            self.reduced += _reduced;
        }
    }

    #[cfg(feature = "snapshots")]
    pub(crate) fn shown(&self) -> (Option<Seq>, Option<Seq>, Size) {
        let archive = self.history_window();
        (archive.first(), archive.last(), archive.size())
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
            PageKind::Newest | PageKind::Latest => (None, None),
            PageKind::Older => (None, Some(self.older?)),
            PageKind::Newer => {
                let after = self.reading.as_ref()?.archive.last()?;
                (Some(after), None)
            }
            PageKind::Around(seq) => (None, Some(seq.next())),
            PageKind::CatchUp => {
                if self.recovery.is_none() {
                    self.lagged = false;
                }
                let recovery = self.recovery.get_or_insert_with(|| Recovery {
                    after: last,
                    before: None,
                    window: HistoryWindow::default(),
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
                forward: kind == PageKind::Newer,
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
                self.open_history(page, false);
                self.replay = Replay::Ready;
            }
            Some(PageKind::Latest) => self.open_history(page, true),
            Some(PageKind::Older) => self.load_history(page, true),
            Some(PageKind::Newer) => self.load_history(page, false),
            Some(PageKind::Around(_)) => self.open_around(page),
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
        self.history.observed = self.history.observed.max(Some(entry.seq));
        if entry.seq == last.map_or(Seq::FIRST, Seq::next) {
            let bytes = encoded_size(entry);
            if !self.list.is_following_tail() && self.history.archive.would_overflow(bytes) {
                self.detach();
            }
            self.history.archive.push(entry, bytes);
        }
        let changed = self.apply_entry(entry, send);
        self.trim_live_history();
        changed
    }

    fn open_history(&mut self, page: ThreadLogPage, latest: bool) {
        self.history.loaded_older = false;
        self.history.older = page.older_before;
        self.history.archive = HistoryWindow::default();
        self.history.archive.add(page, false);
        let copy = self.project(false);
        if latest {
            self.list.set_follow_mode(gpui_kit::FollowMode::Tail);
            self.conversation.new_reply.set(false);
        }
        self.install_copy(copy, true);
    }

    fn open_around(&mut self, page: ThreadLogPage) {
        self.start_reading();
        self.history.older = page.older_before;
        if let Some(reading) = &mut self.history.reading {
            reading.archive = HistoryWindow::default();
            reading.archive.add(page, false);
        }
        let copy = self.project(true);
        self.replace_copy(copy);
    }

    fn load_history(&mut self, page: ThreadLogPage, older: bool) {
        if older {
            self.history.loaded_older = true;
            self.history.older = page.older_before;
        }
        let mut next = self.history.reading.as_ref().map_or_else(
            || self.history.archive.clone(),
            |reading| reading.archive.clone(),
        );
        let first = next.first();
        next.add(page, older);
        if older && next.over_budget() {
            self.start_reading();
        }
        let before_trim = if older { first } else { next.first() };
        next.trim(older);
        if !older && next.first() != before_trim {
            self.history.older = next.first();
        }
        let detached = self.history.detached();
        if let Some(reading) = &mut self.history.reading {
            reading.archive = next;
        } else {
            self.history.archive = next;
        }
        let copy = self.project(detached);
        self.replace_copy(copy);
    }

    fn start_reading(&mut self) {
        if self.history.reading.is_some() {
            return;
        }
        self.history.reading = Some(Reading {
            archive: self.history.archive.clone(),
            copy: self.copy.clone(),
        });
    }

    fn detach(&mut self) {
        if self.history.detached() {
            return;
        }
        self.start_reading();
        self.history.archive.keep_tail();
        self.copy = std::rc::Rc::new(std::cell::RefCell::new(self.project(false)));
    }

    fn trim_live_history(&mut self) {
        if !self.history.archive.over_budget() {
            return;
        }
        self.history.archive.trim(false);
        let copy = self.project(false);
        if self.history.detached() {
            self.copy.replace(copy);
            self.dirty.clear();
        } else {
            self.history.older = self.history.archive.first();
            self.replace_copy(copy);
        }
    }

    fn project(&mut self, reading: bool) -> Thread {
        let mut copy = Thread::new(self.info.id.clone());
        let archive = if reading {
            self.history
                .reading
                .as_ref()
                .map(|reading| &reading.archive)
        } else {
            Some(&self.history.archive)
        };
        let reduced = archive.map_or(0, |archive| archive.project(&mut copy));
        self.history.note_reduced(reduced);
        copy
    }

    fn recover_entries(&mut self, page: ThreadLogPage, send: &mut impl FnMut(Command)) {
        let Some(recovery) = &mut self.history.recovery else {
            return;
        };
        recovery.before = page.older_before;
        recovery.window.add(page, true);
        if recovery.window.over_budget() {
            if let Some(mut recovery) = self.history.recovery.take() {
                recovery.window.trim(false);
                self.replace_live_suffix(recovery.window);
            }
            return;
        }
        if recovery.before.is_some() {
            return;
        }
        let Some(recovery) = self.history.recovery.take() else {
            return;
        };
        let trailing_turn = recovery.window.open_turn();
        let mut last = None;
        for record in recovery.window.entries() {
            match record {
                Record::Entry(entry) => {
                    last = Some(entry.seq);
                    self.apply_live(entry, &mut *send);
                }
                Record::Gap(gap) => {
                    last = Some(gap.last);
                    if self.copy.borrow_mut().apply_gap(gap) {
                        self.history.archive.gap(gap);
                        self.trim_live_history();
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
            self.history.archive.set_open_turn(trailing_turn);
        }
    }

    fn replace_live_suffix(&mut self, suffix: HistoryWindow) {
        if !self.list.is_following_tail() {
            self.detach();
        }
        self.history.archive = suffix;
        let copy = self.project(false);
        if self.history.detached() {
            self.copy.replace(copy);
        } else {
            self.history.older = self.history.archive.first();
            self.replace_copy(copy);
        }
        if !self.copy.borrow().turn_running() {
            self.stop.end();
            self.opening = false;
        }
    }

    fn replace_copy(&mut self, copy: Thread) {
        self.install_copy(copy, false);
    }

    fn install_copy(&mut self, copy: Thread, use_tail: bool) {
        let anchor = self.anchor();
        let tail = self.list.is_following_tail() && (!self.history.detached() || use_tail);
        if !use_tail
            && let Some(reading) = &mut self.history.reading
            && std::rc::Rc::ptr_eq(&reading.copy, &self.copy)
        {
            let previous = self.copy.clone();
            let target = std::rc::Rc::new(std::cell::RefCell::new(copy));
            reading.copy = target.clone();
            self.position_copy(&previous.borrow(), &target.borrow(), anchor, tail);
            return;
        }
        let target = if use_tail {
            self.copy.clone()
        } else {
            self.conversation_copy()
        };
        let previous = if let Some(reading) = self.history.reading.take_if(|_| use_tail) {
            self.copy.replace(copy);
            reading.copy
        } else {
            std::rc::Rc::new(std::cell::RefCell::new(target.replace(copy)))
        };
        let previous = previous.borrow();
        let copy = target.borrow();
        self.position_copy(&previous, &copy, anchor, tail);
    }

    fn position_copy(
        &mut self,
        previous: &Thread,
        copy: &Thread,
        anchor: Option<(Seq, ListOffset)>,
        tail: bool,
    ) {
        position::splice(previous, copy, &self.list);
        position::restore(copy, &self.list, anchor, tail);
        if let Some(open) = &mut self.native
            && let Some(offset) =
                position::move_offset(copy, position::identify(previous, open.parent_scroll))
        {
            open.parent_scroll = offset;
        }
        self.dirty.clear();
        position::remap(previous, copy, &mut self.conversation, &self.expanded);
        self.tool_review
            .borrow_mut()
            .retain(|seq| self.history.contains_shown(seq));
        self.recall.history_changed();
    }

    pub(crate) fn anchor(&self) -> Option<(Seq, ListOffset)> {
        position::anchor(&self.conversation_copy().borrow(), &self.list)
    }

    pub(crate) fn conversation_copy(&self) -> std::rc::Rc<std::cell::RefCell<Thread>> {
        self.history
            .reading
            .as_ref()
            .map_or_else(|| self.copy.clone(), |reading| reading.copy.clone())
    }

    pub(crate) fn release_cached_history(&mut self) -> bool {
        if !self.history.detached() && !self.history.archive.has_sealed_prefix() {
            return false;
        }
        self.history.cancel_read_request();
        self.history.archive.keep_tail();
        self.history.older = self
            .history
            .archive
            .first()
            .filter(|first| *first > Seq::FIRST);
        self.history.loaded_older = false;
        let copy = self.project(false);
        self.install_copy(copy, true);
        true
    }

    pub(crate) fn saved_reading_position(&self) -> Option<(Seq, ListOffset)> {
        let copy = self.conversation_copy();
        let copy = copy.borrow();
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
        if !self.history.contains_shown(anchor.0) {
            return false;
        }
        let Some(offset) = position::move_offset(&self.conversation_copy().borrow(), Some(anchor))
        else {
            return false;
        };
        self.list.pause_following_tail();
        self.list.scroll_to(offset);
        true
    }
}
