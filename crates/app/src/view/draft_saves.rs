//! Draft saves an action asks for, made off the window's thread.
//!
//! An action that wants the drafts on disk (opening a thread, leaving New
//! Thread, Retry) starts a background flush and goes on at once; the text
//! stays in memory and in the writer's queue until a save succeeds. An
//! action that may only continue once the drafts are saved (deleting a
//! thread, quitting after Retry, sending a first message) waits for the
//! flush, never on the window's thread. One flush is out at a time: an ask
//! while one is out is answered by one more flush after it, which holds
//! every edit made in between.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::*;

use super::WorkspaceView;

/// What runs when the flush it waits for finished: whether it saved.
pub(super) type Then =
    Box<dyn FnOnce(&mut WorkspaceView, bool, &mut Window, &mut Context<WorkspaceView>)>;

/// Who waits for which flush.
pub(super) struct Saves<W> {
    /// A flush is out; these wait for it.
    out: Option<Vec<W>>,
    /// Asked for after it left: one more flush follows; these wait for it.
    next: Option<Vec<W>>,
}

impl<W> Default for Saves<W> {
    fn default() -> Self {
        Self {
            out: None,
            next: None,
        }
    }
}

impl<W> Saves<W> {
    /// Asks for a flush holding every edit so far. True: start one now.
    pub(super) fn ask(&mut self, waiter: Option<W>) -> bool {
        match &mut self.out {
            None => {
                self.out = Some(waiter.into_iter().collect());
                true
            }
            Some(_) => {
                self.next.get_or_insert_with(Vec::new).extend(waiter);
                false
            }
        }
    }

    /// The flush that was out finished: who waited for it, and whether to
    /// start the next one.
    pub(super) fn finished(&mut self) -> (Vec<W>, bool) {
        let done = self.out.take().unwrap_or_default();
        self.out = self.next.take();
        let again = self.out.is_some();
        (done, again)
    }

    #[cfg(any(test, feature = "snapshots"))]
    pub(super) fn out(&self) -> bool {
        self.out.is_some()
    }
}

impl WorkspaceView {
    /// Saves the drafts in the background; `then` runs on the window's
    /// thread once a flush holding every edit so far has finished.
    pub(super) fn save_drafts_then(
        &mut self,
        then: Option<Then>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.conversation.draft_saves.ask(then) {
            self.start_draft_flush(window, cx);
        }
    }

    fn start_draft_flush(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let flush = self.conversation.drafts.begin_flush();
        cx.spawn_in(window, async move |view, cx| {
            let result = flush.await;
            let _ = view.update_in(cx, |view, window, cx| {
                view.draft_flush_finished(result, window, cx);
            });
        })
        .detach();
    }

    pub(in crate::view) fn draft_flush_finished(
        &mut self,
        result: std::io::Result<Option<std::collections::BTreeMap<String, SharedString>>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let saved = self.conversation.drafts.end_flush(result);
        if matches!(saved, Ok(true)) {
            self.load_reopened_drafts(window, cx);
        }
        let (waiting, again) = self.conversation.draft_saves.finished();
        if again {
            self.start_draft_flush(window, cx);
        }
        for then in waiting {
            then(self, saved.is_ok(), window, cx);
        }
        cx.notify();
    }
}

/// How long anything waits for the draft writer's answer before the person
/// is told and offered a way on: the writer's own deadline for a save.
/// A first message's start, Delete, Retry and Quit all wait this long.
pub(super) const WRITER_BOUND: Duration = crate::composer::drafts::SAVE_DEADLINE;
pub(super) const START_SAVE_BOUND: Duration = WRITER_BOUND;

/// How a bounded wait for a draft save ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Saved {
    Yes,
    Failed,
    /// The writer has not answered within [`WRITER_BOUND`]; the text stays
    /// in memory and in the writer's queue.
    NotYet,
}

/// What runs when a bounded wait ends, whichever way.
pub(super) type Within =
    Box<dyn FnOnce(&mut WorkspaceView, Saved, &mut Window, &mut Context<WorkspaceView>)>;

impl WorkspaceView {
    /// Saves the drafts in the background and runs `then` once a flush
    /// holding every edit so far answered, or once [`WRITER_BOUND`] passed
    /// without an answer, whichever is first. Never both.
    pub(super) fn save_drafts_within(
        &mut self,
        then: Within,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let slot = Rc::new(RefCell::new(Some(then)));
        let answered = Rc::clone(&slot);
        let waiter: Then = Box::new(move |view, saved, window, cx| {
            let then = answered.borrow_mut().take();
            if let Some(then) = then {
                let saved = if saved { Saved::Yes } else { Saved::Failed };
                then(view, saved, window, cx);
            }
        });
        cx.spawn_in(window, async move |view, cx| {
            cx.background_executor().timer(WRITER_BOUND).await;
            let then = slot.borrow_mut().take();
            if let Some(then) = then {
                let _ = view.update_in(cx, |view, window, cx| {
                    then(view, Saved::NotYet, window, cx);
                });
            }
        })
        .detach();
        self.save_drafts_then(Some(waiter), window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::Saves;

    #[test]
    fn one_flush_is_out_and_an_ask_meanwhile_gets_the_next() {
        let mut saves = Saves::default();
        assert!(saves.ask(Some("open")), "the first ask starts a flush");
        assert!(!saves.ask(Some("delete")), "a second waits for the next");
        assert!(!saves.ask(None));
        assert!(!saves.ask(Some("retry")));
        assert_eq!(saves.finished(), (vec!["open"], true));
        assert!(saves.out());
        assert_eq!(saves.finished(), (vec!["delete", "retry"], false));
        assert!(!saves.out());
        assert!(saves.ask(None), "with none out, an ask starts one again");
        assert_eq!(saves.finished(), (vec![], false));
    }
}
