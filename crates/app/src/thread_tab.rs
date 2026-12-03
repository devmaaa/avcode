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
use crate::thread::{Applied, Item, Thread};
use crate::{rejection, theme};

pub(crate) mod copy_notice;
mod decisions;
mod permissions;
mod replay;
pub(crate) use replay::{PageKind, Preparation, Prepared};
#[cfg(feature = "snapshots")]
pub(crate) use replay::{Size as HistorySize, WINDOW_BYTES, WINDOW_ENTRIES};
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
    /// Return was pressed while a turn ran; the composer says why nothing
    /// was sent for as long as that turn runs.
    pub(crate) return_while_running: bool,
    pub(crate) native: Option<crate::conversation::native::Open>,
    pub(crate) submission: Submission,
    pub(crate) stop: Stop,
    pub(crate) opening: bool,
    pub(crate) notice: Option<SharedString>,
    /// What Copy thread is doing or did, apart from the composer's notices.
    pub(crate) copy_status: Option<copy_notice::CopyNotice>,
    pub(crate) replay: Replay,
    pub(crate) history: replay::History,
    pub(crate) decisions: decisions::Decisions,
    pub(crate) tool_review: Rc<RefCell<crate::thread::tool_review::ToolReview>>,
    /// The withheld input of waiting requests, read back for review.
    pub(crate) permission_inputs: std::collections::HashMap<
        avcode_events::PermissionId,
        crate::permission::full_input::FullInput,
    >,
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
            return_while_running: false,
            native: None,
            submission: Submission::default(),
            stop: Stop::default(),
            opening: false,
            notice: None,
            copy_status: None,
            dirty: BTreeSet::new(),
            replay: Replay::Ready,
            history: replay::History::default(),
            decisions: decisions::Decisions::default(),
            tool_review: Rc::default(),
            permission_inputs: std::collections::HashMap::new(),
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
        let settled =
            matches!(entry.event, ThreadEvent::TurnEnd { .. }).then(|| self.settling_items());
        let applied = self.apply_to_copy(entry);
        let recovered = !matches!(applied, Applied::Gap { .. }) && self.clear_save_failure();
        match applied {
            Applied::Changed(index) => {
                self.dirty.insert(index);
                self.dirty
                    .extend(self.copy.borrow().permissions_changed_by(index));
                self.note_search(index, &entry.event);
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
            if let Some(open) = self.native.as_mut().filter(|_| !self.history.detached()) {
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
                self.copy_status = self
                    .copy_status
                    .and_then(copy_notice::CopyNotice::after_prompt);
                self.save_failed = false;
            }
            ThreadEvent::TurnEnd {
                reason: StopReason::Completed,
                ..
            } => {
                // The turn the person was told about is over.
                self.return_while_running = false;
                self.opening = false;
                if let Some(command) = self.prepare_seed() {
                    send(command);
                }
            }
            ThreadEvent::TurnEnd { .. } => {
                self.return_while_running = false;
                self.opening = false;
                self.stop_seeding();
            }
            _ => {}
        }
        true
    }

    fn note_search(&mut self, index: usize, event: &ThreadEvent) {
        if self.history.detached() {
            return;
        }
        // The search corpus tracks the mounted conversation. Count text
        // that changes once per batch, when the text settles.
        if matches!(
            event,
            ThreadEvent::MessageChunk { .. }
                | ThreadEvent::ThoughtChunk { .. }
                | ThreadEvent::ProposedPlanChunk { .. }
                | ThreadEvent::MessageCorrected { .. }
                | ThreadEvent::ThoughtCorrected { .. }
                | ThreadEvent::ModelRefusalRetried { .. }
                | ThreadEvent::AnswerRetracted { .. }
        ) {
            self.conversation.search.defer_streamed(index);
        } else {
            self.conversation
                .search
                .update_item(index, &self.copy.borrow());
        }
    }

    fn apply_to_copy(&mut self, entry: &ThreadLogEntry) -> Applied {
        self.copy.borrow_mut().apply(entry)
    }

    fn settling_items(&mut self) -> Vec<usize> {
        let copy = self.copy.borrow();
        if let Some(open) = self.native.as_mut().filter(|_| !self.history.detached()) {
            open.note_turn_end(&copy);
        }
        let native = copy
            .pending()
            .filter_map(|index| match &copy.items()[index] {
                Item::Permission {
                    subagent: Some(owner),
                    ..
                } => copy.native.slot(owner),
                _ => None,
            });
        copy.timeline
            .active_group()
            .into_iter()
            .chain(copy.pending())
            .chain(native)
            .chain(copy.first_reply_of_active_turn())
            .collect()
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
                    && matches!(item, Item::Permission { outcome: None, .. }))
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
        !self.history.detached()
            && (!self.dirty.is_empty()
                || self.list.item_count() != self.copy.borrow().timeline.rows().len())
    }

    /// Settles the text a batch changed, once: reflows the answers a
    /// correction changed, marks every changed row for drawing, and counts
    /// each for Find once.
    pub(crate) fn flush_streamed_search(&mut self) {
        let changed = self.copy.borrow_mut().take_changed_text();
        for index in changed.root {
            self.dirty.insert(index);
            if !self.history.detached() {
                self.conversation.search.defer_streamed(index);
            }
        }
        {
            let copy = self.copy.borrow();
            self.dirty.extend(
                changed
                    .native
                    .iter()
                    .filter_map(|(id, _)| copy.native.slot(id)),
            );
        }
        if let Some(open) = self.native.as_mut().filter(|_| !self.history.detached()) {
            open.note_text(&changed.native);
        }
        if !self.history.detached() {
            self.conversation.search.flush_streamed(&self.copy.borrow());
        }
    }

    /// Remeasures the row of the tool whose saved content at `seq` was
    /// loaded or let go, in the thread's list and in an open native
    /// subagent's list: one row each, found by the saved entry.
    pub(crate) fn remeasure_tool_review(&self, seq: avcode_events::Seq) {
        let shown = self.conversation_copy();
        let copy = shown.borrow();
        if let Some(row) = copy
            .saved_content_item(seq)
            .and_then(|index| copy.timeline.row(index))
        {
            self.list.remeasure_items(row..row + 1);
        }
        if let Some(open) = &self.native
            && let Some(agent) = copy.native.get(&open.id)
            && let Some(index) = agent.timeline.saved_content_item(seq)
        {
            open.remeasure(&agent.timeline, index);
        }
    }

    pub(crate) fn sync_list(&mut self) {
        if self.history.detached() {
            self.dirty.clear();
            return;
        }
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

#[cfg(test)]
mod permission_tests;
#[cfg(test)]
mod recheck_permission_tests;

#[cfg(test)]
mod correction_tests;
