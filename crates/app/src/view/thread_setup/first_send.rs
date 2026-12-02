//! Sending a New Thread's first message. Its start is saved before the
//! engine hears of it, so a crash can never send it twice; the save runs
//! off the window's thread ([`super::super::draft_saves`]) and the form
//! shows "Starting…" meanwhile. A save that fails, or has not answered
//! within the writer's own deadline, leaves the message ready to send again
//! and says so.

use avcode_events::{Command, RequestId, ThreadId};
use gpui_kit::*;

use super::super::WorkspaceView;
use super::super::draft_saves::{START_SAVE_BOUND, Then};
use crate::composer::drafts::first::Place;
use crate::new_thread::Edit;

const NOT_SAVED: &str = "Couldn’t save the first message before sending. Retry saving your drafts.";

/// A first message on its way: what to send once its start is saved.
struct FirstSend {
    place: Place,
    thread: ThreadId,
    request: RequestId,
    command: Command,
    prompt: String,
}

impl WorkspaceView {
    pub(super) fn send_first(
        &mut self,
        request: RequestId,
        command: Command,
        prompt: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(place) = self.first_place() else {
            return;
        };
        let thread = avcode_engine::Engine::new_thread_id();
        self.new_thread.apply(Edit::Saving(thread.clone()));
        self.bound_first_send(place.clone(), thread.clone(), window, cx);
        let send = FirstSend {
            place,
            thread,
            request,
            command,
            prompt,
        };
        if self.conversation.drafts.unreadable() {
            // The store is tried again first; the start is recorded after.
            let then: Then = Box::new(move |view, _, window, cx| {
                view.mark_first_send(send, window, cx);
            });
            self.save_drafts_then(Some(then), window, cx);
        } else {
            self.mark_first_send(send, window, cx);
        }
        cx.notify();
    }

    fn mark_first_send(&mut self, send: FirstSend, window: &mut Window, cx: &mut Context<Self>) {
        if self.new_thread.saving() != Some(&send.thread) {
            return;
        }
        if self
            .conversation
            .drafts
            .mark_start(&send.place, send.thread.clone())
            .is_err()
        {
            self.first_send_failed(cx);
            return;
        }
        let then: Then = Box::new(move |view, saved, _, cx| view.first_send_saved(send, saved, cx));
        self.save_drafts_then(Some(then), window, cx);
    }

    fn first_send_saved(&mut self, send: FirstSend, saved: bool, cx: &mut Context<Self>) {
        let current = self.new_thread.saving() == Some(&send.thread);
        let durable =
            self.conversation
                .drafts
                .start_saved(&send.place, &send.thread, saved && current);
        if !durable {
            if current {
                self.first_send_failed(cx);
            }
            return;
        }
        self.conversation.first_send_bound = None;
        self.dispatch_start(
            send.request,
            send.command,
            Some(send.prompt),
            Some(send.thread),
            cx,
        );
    }

    /// The bound on the wait: past it the message is ready to send again.
    /// A save that answers later finds the form moved on and only settles
    /// the start it recorded.
    fn bound_first_send(
        &mut self,
        place: Place,
        thread: ThreadId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.conversation.first_send_bound = Some(cx.spawn_in(window, async move |view, cx| {
            cx.background_executor().timer(START_SAVE_BOUND).await;
            let _ = view.update(cx, |view, cx| {
                if view.new_thread.saving() == Some(&thread) {
                    view.conversation.drafts.start_saved(&place, &thread, false);
                    view.first_send_failed(cx);
                }
            });
        }));
    }

    fn first_send_failed(&mut self, cx: &mut Context<Self>) {
        self.conversation.first_send_bound = None;
        self.new_thread.apply(Edit::Rejected(NOT_SAVED.into()));
        cx.notify();
    }
}
