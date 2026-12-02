//! Checks the current review and sends the answer to the engine.

use std::time::Instant;

use avcode_events::{Command, PermissionOutcome, Seq};
use gpui_kit::{Context, Window};

use super::{Availability, DecisionId, Item, Key, Page, Presented, WorkspaceView};

enum ReviewAnswer {
    Refuse,
    Allow(Seq),
}

impl ReviewAnswer {
    fn reviewed_through(self) -> Option<Seq> {
        match self {
            Self::Refuse => None,
            Self::Allow(seq) => Some(seq),
        }
    }
}

impl WorkspaceView {
    pub(crate) fn answer_permission(
        &mut self,
        command: Command,
        presented: Option<Presented>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.send_permission_answer(command, presented, false, window, cx);
    }

    pub(in crate::view) fn answer_attention_permission(
        &mut self,
        command: Command,
        presented: Option<Presented>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.send_permission_answer(command, presented, true, window, cx);
    }

    fn send_permission_answer(
        &mut self,
        command: Command,
        presented: Option<Presented>,
        attention: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Command::AnswerPermission {
            thread,
            id,
            outcome,
            ..
        } = command
        else {
            return;
        };
        if attention != (self.shell.page == Page::Attention)
            || self.permission_resolved(&thread, &id)
        {
            return;
        }
        let key = Key::new(&thread, &id);
        let since = if attention {
            self.shell.attention.answerable(&key)
        } else {
            self.shown_thread_permission(&key)
        };
        let Some(since) = since else { return };
        let now = cx.background_executor().now();
        if self.permission_availability(&key, since, cx) != Availability::Ready
            || (!attention && self.dock.measured.settling(now))
            || self.menu.is_some()
            || self.new_thread.draft.is_some()
        {
            return;
        }
        let Some(answer) = self.reviewed_permission_answer(&key, &outcome, presented, now) else {
            return;
        };
        let request = self.request_id();
        let reviewed_through = answer.reviewed_through();
        if !self
            .permissions
            .answers
            .start(key.clone(), since, now, request)
        {
            return;
        }
        #[cfg(feature = "snapshots")]
        self.permissions.sent.push(id.clone());
        self.send_command(Command::AnswerPermission {
            thread,
            id,
            outcome,
            request: Some(request),
            reviewed_through,
        });
        if attention {
            let focus = self
                .shell
                .attention
                .next_after(&key)
                .and_then(|next| self.attention_answer_focus(next))
                .unwrap_or(&self.shell.attention_focus);
            focus.focus(window, cx);
        } else {
            self.focus_input(window, cx);
        }
        cx.notify();
    }

    /// Every allowing answer must match the version drawn by the surface
    /// that initiated it and the current facts from the owning thread copy.
    fn reviewed_permission_answer(
        &self,
        key: &Key,
        outcome: &PermissionOutcome,
        presented: Option<Presented>,
        now: Instant,
    ) -> Option<ReviewAnswer> {
        let tab = self.tab_index(&key.thread).map(|index| &self.tabs[index]);
        let copy = tab.map(|tab| tab.copy.borrow());
        let options = copy
            .as_deref()
            .and_then(|copy| copy.pending_permission(&key.permission))
            .and_then(|item| match item {
                Item::Permission { options, .. } => Some(options.as_slice()),
                _ => None,
            })
            .or_else(|| self.shell.attention.options(key));
        if !crate::permission::allowed(outcome, options?)? {
            return Some(ReviewAnswer::Refuse);
        }
        let tab = tab?;
        let current = if self.shell.page == Page::Attention {
            self.shell.attention.presented(key)
        } else {
            tab.permission_presented(&key.permission).filter(|_| {
                matches!(self.dock.measured.visible(&key.thread),
                    Some(DecisionId::Permission(id)) if id == key.permission)
            })
        };
        let review = tab.permission_review(&key.permission)?;
        if current != presented || review.blocked(presented, now).is_some() {
            return None;
        }
        Some(ReviewAnswer::Allow(copy?.last_seq()?))
    }

    fn shown_thread_permission(&self, key: &Key) -> Option<Instant> {
        let (current, since, resolved) = self.permissions.thread.value()?;
        if resolved
            || current.thread != key.thread
            || !matches!(&current.id, DecisionId::Permission(id) if id == &key.permission)
            || self.shell_captures_text()
            || !self.decision_is_front(current)
        {
            return None;
        }
        Some(since)
    }
}
