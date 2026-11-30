//! Window state for one thread and its virtual list.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashSet};
use std::ops::RangeInclusive;
use std::rc::Rc;

use avcode_engine::Script;
use avcode_events::{
    Command, DriverSpec, RejectionKind, StopReason, ThreadEvent, ThreadInfo, ThreadLogEntry,
};
use gpui_kit::{FollowMode, ListAlignment, ListState, SharedString};

use crate::composer::{
    recall::Recall,
    submission::{Stop, Submission},
};
use crate::conversation::position::Position;
use crate::thread::{Applied, Thread};
use crate::{rejection, theme};

mod replay;
pub(crate) use replay::PageKind;
mod submission;
mod visibility;

pub(crate) struct ThreadTab {
    pub(crate) info: ThreadInfo,
    pub(crate) copy: Rc<RefCell<Thread>>,
    pub(crate) list: ListState,
    pub(crate) conversation: Position,
    pub(crate) recall: Recall,
    pub(crate) expanded: Rc<RefCell<HashSet<usize>>>,
    pub(crate) draft: SharedString,
    pub(crate) draft_cursor: Option<crate::composer::editors::Cursor>,
    pub(crate) draft_limit_notice: bool,
    pub(crate) native: Option<crate::conversation::native::Open>,
    pub(crate) submission: Submission,
    pub(crate) stop: Stop,
    pub(crate) opening: bool,
    pub(crate) notice: Option<SharedString>,
    pub(crate) replay: Replay,
    pub(crate) history: replay::History,
    dirty: BTreeSet<usize>,
    save_failed: bool,
    engine_gone: bool,
    seed_turns: RangeInclusive<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Replay {
    Ready,
    Waiting,
    Failed,
}

impl ThreadTab {
    pub(crate) fn new(info: ThreadInfo, fresh: bool) -> Self {
        let seed_turns = match &info.driver {
            DriverSpec::Scripted { script } if fresh => Script::history_turns(script),
            _ => 0,
        };
        let list = ListState::new(0, ListAlignment::Top, theme::OVERDRAW);
        list.set_follow_mode(FollowMode::Tail);
        Self {
            copy: Rc::new(RefCell::new(Thread::new(info.id.clone()))),
            info,
            list,
            expanded: Rc::default(),
            conversation: Position::default(),
            recall: Recall::default(),
            draft: SharedString::default(),
            draft_cursor: None,
            draft_limit_notice: false,
            native: None,
            submission: Submission::default(),
            stop: Stop::default(),
            opening: false,
            notice: None,
            dirty: BTreeSet::new(),
            replay: Replay::Ready,
            history: replay::History::default(),
            save_failed: false,
            engine_gone: false,
            seed_turns: 1..=seed_turns,
        }
    }

    pub(crate) fn ready(&self) -> bool {
        self.replay == Replay::Ready && !self.seeding() && !self.save_failed
    }

    pub(crate) fn failed_to_save(&self) -> bool {
        self.save_failed
    }

    pub(crate) fn running(&self) -> bool {
        !self.save_failed && !self.engine_gone && self.copy.borrow().turn_running()
    }

    pub(crate) fn seeding(&self) -> bool {
        !self.seed_turns.is_empty()
    }

    pub(crate) fn prepare_seed(&mut self) -> Option<Command> {
        let number = self.seed_turns.next()?;
        let text = if number.is_multiple_of(3) {
            format!(
                "Review log entry **{number:03}**. Does its position match the recorded sequence?"
            )
        } else {
            format!("Check log entry **{number:03}**.")
        };
        self.prepare_prompt(text, None)
    }

    pub(super) fn apply_entry(
        &mut self,
        entry: &ThreadLogEntry,
        send: impl FnOnce(Command),
    ) -> bool {
        if self
            .copy
            .borrow()
            .last_seq()
            .is_some_and(|seq| entry.seq <= seq)
        {
            return false;
        }
        let settled = matches!(entry.event, ThreadEvent::TurnEnd { .. }).then(|| {
            let copy = self.copy.borrow();
            if let Some(open) = &mut self.native {
                open.note_turn_end(&copy);
            }
            let pending = copy.pending();
            let native = copy
                .pending()
                .filter_map(|index| match &copy.items()[index] {
                    crate::thread::Item::Permission {
                        subagent: Some(owner),
                        ..
                    } => copy.native.slot(owner),
                    _ => None,
                });
            copy.timeline
                .active_group()
                .into_iter()
                .chain(pending)
                .chain(native)
                .collect::<Vec<_>>()
        });
        let applied = self.copy.borrow_mut().apply(entry);
        let recovered = !matches!(applied, Applied::Gap { .. }) && self.clear_save_failure();
        match applied {
            Applied::Changed(index) => {
                self.dirty.insert(index);
                self.dirty
                    .extend(self.copy.borrow().permissions_changed_by(index));
                if matches!(
                    entry.event,
                    ThreadEvent::MessageChunk { .. } | ThreadEvent::ThoughtChunk { .. }
                ) {
                    self.conversation.search.defer_streamed(index);
                } else {
                    self.conversation
                        .search
                        .update_item(index, &self.copy.borrow().items()[index]);
                }
                if matches!(entry.event, ThreadEvent::MessageChunk { .. })
                    && !self.list.is_following_tail()
                {
                    self.conversation.new_reply.set(true);
                }
            }
            Applied::Other => {}
            Applied::Skipped => {
                if matches!(entry.event, ThreadEvent::Unknown) {
                    log::debug!("unknown thread event in thread {}", self.copy.borrow().id());
                }
                return recovered;
            }
            Applied::Gap { .. } => return false,
        }
        {
            let copy = self.copy.borrow();
            self.dirty.extend(copy.native_dirty());
            if let Some(open) = &mut self.native {
                open.note(&copy, entry);
            }
        }
        if let Some(settled) = settled {
            self.dirty.extend(settled);
            self.stop.end();
            self.conversation.decision_shown = None;
        }
        match &entry.event {
            ThreadEvent::UserMessage { .. } => {
                self.submission.finish_seed();
                self.notice = None;
                self.save_failed = false;
                self.recall = Recall::default();
            }
            ThreadEvent::TurnEnd {
                reason: StopReason::Completed,
                ..
            } => {
                self.opening = false;
                if let Some(command) = self.prepare_seed() {
                    send(command);
                }
            }
            ThreadEvent::TurnEnd { .. } => {
                self.opening = false;
                self.stop_seeding();
            }
            _ => {}
        }
        true
    }

    pub(crate) fn stop_seeding(&mut self) {
        self.seed_turns = RangeInclusive::new(1, 0);
    }

    pub(crate) fn command_rejected(&mut self, kind: RejectionKind) -> bool {
        if kind == RejectionKind::NoTurnRunning {
            // The thread task can finish before it services a queued Stop.
            // The saved turn end is the authoritative outcome.
            return false;
        }
        let Some(notice) = rejection::notice(kind, rejection::Scope::Thread) else {
            return false;
        };
        if matches!(
            kind,
            RejectionKind::TurnRunning | RejectionKind::ThreadNotFound
        ) && self.submission.finish_seed()
        {
            self.stop_seeding();
        }
        if self.save_failed {
            return false;
        }
        self.notice = Some(notice.into());
        true
    }

    pub(crate) fn save_failed(&mut self, reason: String) {
        self.save_failed = self.copy.borrow().turn_running();
        self.submission.finish_seed();
        self.stop.end();
        self.stop_seeding();
        self.notice = Some(reason.into());
        let copy = self.copy.borrow();
        self.dirty
            .extend(copy.items().iter().enumerate().filter_map(|(index, item)| {
                (copy.in_running_turn(index)
                    && matches!(item, crate::thread::Item::Permission { outcome: None, .. }))
                .then_some(index)
            }));
        drop(copy);
        self.end_unsaved_turn();
    }

    pub(crate) fn end_unsaved_turn(&mut self) {
        let mut copy = self.copy.borrow_mut();
        if copy.turn_running() {
            self.dirty.extend(copy.timeline.rows());
            copy.settle_turn(StopReason::Interrupted, None, 0);
        }
    }

    pub(crate) fn clear_save_failure(&mut self) -> bool {
        if !std::mem::take(&mut self.save_failed) {
            return false;
        }
        self.notice = None;
        true
    }

    pub(crate) fn parent_list_changed(&self) -> bool {
        !self.dirty.is_empty() || self.list.item_count() != self.copy.borrow().timeline.rows().len()
    }

    pub(crate) fn flush_streamed_search(&mut self) {
        self.conversation
            .search
            .flush_streamed(self.copy.borrow().items());
    }

    pub(crate) fn sync_list(&mut self) {
        let count = self.list.item_count();
        let copy = self.copy.borrow();
        let updated = copy.timeline.rows().len();
        if updated > count {
            self.list.splice(count..count, updated - count);
        }
        let rows = self
            .dirty
            .iter()
            .filter_map(|&index| copy.timeline.row(index))
            .filter(|&row| row < count)
            .collect::<BTreeSet<_>>();
        for row in rows {
            self.list.remeasure_items(row..row + 1);
        }
        if self.list.is_following_tail() {
            self.conversation.new_reply.set(false);
        }
        self.dirty.clear();
    }
}

#[cfg(test)]
mod tests;
