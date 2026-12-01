//! Routes permission choices from the visible card to the exact engine request.

mod input;
mod state;

use std::{
    collections::{HashMap, HashSet},
    time::Instant,
};

use avcode_events::{
    Command, PermissionId, PermissionOptionKind, PermissionOutcome, RequestId, ThreadId,
};
use gpui_kit::*;

use crate::theme::scale::{border, column};

use self::state::{Answers, ThreadCard};
use super::{WorkspaceView, shell::Page};
use crate::thread::questions::DecisionId;
use crate::{composer::permission_card, thread::Item, thread_tab::ThreadTab};
pub(crate) use state::Availability;
pub(crate) use state::SETTLING_TIME;
pub(super) use state::{DecisionKey, Key};

#[derive(Default)]
pub(super) struct Permissions {
    answers: Answers,
    pub(super) thread: ThreadCard,
    expanded: HashSet<Key>,
    focus: HashMap<Key, FocusHandle>,
    redraw: Option<(Instant, Task<()>)>,
}

impl WorkspaceView {
    pub(super) fn present_permissions(&mut self, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let active = self
            .active_index()
            .filter(|_| self.shell.page != Page::Attention && self.new_thread.draft.is_none());
        if let Some(index) = active {
            let tab = &mut self.tabs[index];
            let next = selected_decision(tab);
            if next.is_some() {
                tab.conversation.decision_shown.clone_from(&next);
            }
            let pending = tab.copy.borrow();
            let next = next.map(|id| DecisionKey {
                thread: tab.info.id.clone(),
                id,
            });
            self.permissions
                .thread
                .show(next, Some(&tab.info.id), now, |id| {
                    tab.running() && decision_pending(&pending, id)
                });
        } else {
            self.permissions.thread.show(None, None, now, |_| false);
        }
        let attention = self
            .shell
            .attention
            .present(self.shell.page == Page::Attention, now);
        self.sync_attention_focus(cx);
        let thread = self
            .permissions
            .thread
            .value()
            .map(|(_, since, _)| since + SETTLING_TIME);
        self.wake_permission_cards(
            thread
                .into_iter()
                .chain(attention)
                .filter(|&time| time > now)
                .min(),
            now,
            cx,
        );
    }

    fn sync_attention_focus(&mut self, cx: &App) {
        if self.shell.page != Page::Attention {
            self.permissions.focus.clear();
            return;
        }
        let mut focus = std::mem::take(&mut self.permissions.focus);
        self.permissions.focus = self
            .shell
            .attention
            .visible_keys()
            .map(|key| {
                (
                    key.clone(),
                    focus.remove(key).unwrap_or_else(|| cx.focus_handle()),
                )
            })
            .collect();
    }

    pub(in crate::view) fn attention_answer_focus(&self, key: &Key) -> Option<&FocusHandle> {
        self.permissions.focus.get(key)
    }

    fn wake_permission_cards(&mut self, at: Option<Instant>, now: Instant, cx: &mut Context<Self>) {
        if self.permissions.redraw.as_ref().map(|(time, _)| *time) == at {
            return;
        }
        self.permissions.redraw = at.map(|at| {
            let task = cx.spawn(async move |view, cx| {
                cx.background_executor().timer(at.duration_since(now)).await;
                let _ = view.update(cx, |_, cx| cx.notify());
            });
            (at, task)
        });
    }

    pub(super) fn draw_decision_card(
        &self,
        tab: &ThreadTab,
        width: Pixels,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let (key, since, resolved) = self.permissions.thread.value()?;
        if key.thread != tab.info.id {
            return None;
        }
        let DecisionId::Permission(id) = &key.id else {
            return self.draw_question_card(tab, (key, since, resolved), window, cx);
        };
        let status = if resolved {
            Availability::Resolved
        } else if input::needs_history(tab, id) {
            Availability::Loading
        } else {
            self.permission_availability(&Key::new(&key.thread, id), since, cx)
        };
        permission_card::render(
            tab,
            &self.conversation.permission_focus,
            id,
            status,
            permission_card::target::Layout {
                expanded: self
                    .permissions
                    .expanded
                    .contains(&Key::new(&key.thread, id)),
                width: width.min(column::WIDTH)
                    - (column::GUTTER + column::CARD_INSET + border::EMPHASIS) * 2.
                    - border::hairline(window.scale_factor()) * 6.,
            },
            cx,
        )
    }

    pub(super) fn selected_permission(&self) -> Option<PermissionId> {
        selected(&self.tabs[self.active_index()?])
    }

    pub(super) fn permission_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = &event.keystroke;
        if event.is_held
            && !key.modifiers.modified()
            && matches!(key.key.as_str(), "enter" | "space")
            && (self.shell.page == Page::Attention
                || self
                    .conversation
                    .permission_focus
                    .contains_focused(window, cx))
        {
            cx.stop_propagation();
            return;
        }
        if !(key.modifiers.platform
            && !key.modifiers.shift
            && !key.modifiers.alt
            && !key.modifiers.control)
            || self.menu.is_some()
            || self.shell_captures_text()
            || self.shell.focus.is_focused(window)
            || self.new_thread.draft.is_some()
        {
            return;
        }
        let kind = match key.key.as_str() {
            "1" => PermissionOptionKind::AllowOnce,
            "2" => PermissionOptionKind::AllowAlways,
            "3" => PermissionOptionKind::RejectOnce,
            _ => return,
        };
        if self.selected_permission().is_some() {
            cx.stop_propagation();
            if !event.is_held
                && let Some(command) = self.permission_command(kind)
            {
                self.answer_permission(command, window, cx);
            }
        }
    }

    fn permission_command(&self, kind: PermissionOptionKind) -> Option<Command> {
        let tab = &self.tabs[self.active_index()?];
        let id = selected(tab)?;
        let copy = tab.copy.borrow();
        let Item::Permission { options, grant, .. } = copy.pending_permission(&id)? else {
            return None;
        };
        if kind == PermissionOptionKind::AllowAlways && grant.is_none() {
            return None;
        }
        let option = options
            .iter()
            .find(|option| option.kind == kind)?
            .id
            .clone();
        Some(Command::AnswerPermission {
            thread: tab.info.id.clone(),
            id,
            outcome: PermissionOutcome::Selected { option },
            request: None,
        })
    }

    pub(crate) fn answer_permission(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.send_permission_answer(command, false, window, cx);
    }

    pub(in crate::view) fn answer_attention_permission(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.send_permission_answer(command, true, window, cx);
    }

    fn send_permission_answer(
        &mut self,
        command: Command,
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
        if self.conversation.disconnected || self.menu.is_some() || self.new_thread.draft.is_some()
        {
            return;
        }
        let request = self.request_id();
        if !self.permissions.answers.start(
            key.clone(),
            since,
            cx.background_executor().now(),
            request,
        ) {
            return;
        }
        self.send_command(Command::AnswerPermission {
            thread,
            id,
            outcome,
            request: Some(request),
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

    fn shown_thread_permission(&self, key: &Key) -> Option<Instant> {
        let (current, since, resolved) = self.permissions.thread.value()?;
        if resolved
            || current.thread != key.thread
            || !matches!(&current.id, DecisionId::Permission(id) if id == &key.permission)
            || self.shell_captures_text()
            || self.active.as_ref() != Some(&key.thread)
        {
            return None;
        }
        let tab = &self.tabs[self.active_index()?];
        (selected(tab).as_ref() == Some(&key.permission)
            && !input::needs_history(tab, &key.permission))
        .then_some(since)
    }

    pub(in crate::view) fn permission_availability(
        &self,
        key: &Key,
        since: Instant,
        cx: &App,
    ) -> Availability {
        if self.conversation.disconnected {
            return Availability::Settling;
        }
        self.permissions
            .answers
            .availability(key, since, cx.background_executor().now())
    }

    pub(crate) fn toggle_permission_target(
        &mut self,
        thread: &ThreadId,
        id: &PermissionId,
        cx: &mut Context<Self>,
    ) {
        let key = Key::new(thread, id);
        if self.shell.page == Page::Attention {
            self.shell.attention.toggle_target(&key);
        } else if !self.permissions.expanded.remove(&key) {
            self.permissions.expanded.insert(key);
        }
        cx.notify();
    }

    pub(super) fn permission_rejected(
        &mut self,
        thread: Option<&ThreadId>,
        request: RequestId,
    ) -> bool {
        let Some(key) = self.permissions.answers.reject(thread, request) else {
            return false;
        };
        if self.shell.page == Page::Attention {
            self.shell.notice = Some("Couldn’t send the permission answer. Try again.".into());
        } else if let Some(index) = self.tab_index(&key.thread) {
            self.tabs[index].notice =
                Some("Couldn’t send the permission answer. Try again.".into());
        }
        true
    }

    pub(super) fn permissions_in_summary(&mut self, summary: &avcode_events::ThreadSummary) {
        let thread = &summary.info.id;
        let Some(previous) = self.shell.summaries.get(thread) else {
            return;
        };
        let pending = |id: &PermissionId| {
            !previous
                .pending_permissions
                .iter()
                .any(|request| &request.id == id)
                || summary
                    .pending_permissions
                    .iter()
                    .any(|request| &request.id == id)
        };
        self.permissions.answers.retain(thread, pending);
        self.permissions
            .expanded
            .retain(|key| &key.thread != thread || pending(&key.permission));
    }

    pub(super) fn permissions_in_copy(&mut self, index: usize) {
        let tab = &self.tabs[index];
        let copy = tab.copy.borrow();
        if !tab.history.is_current(copy.last_seq()) {
            return;
        }
        let pending = |id: &PermissionId| {
            copy.permission_position(id).is_none() || copy.pending_permission(id).is_some()
        };
        self.permissions.answers.retain(&tab.info.id, pending);
        self.permissions
            .expanded
            .retain(|key| key.thread != tab.info.id || pending(&key.permission));
    }

    fn permission_resolved(&self, thread: &ThreadId, id: &PermissionId) -> bool {
        self.tab_index(thread).is_some_and(|index| {
            let copy = self.tabs[index].copy.borrow();
            copy.permission_position(id).is_some() && copy.pending_permission(id).is_none()
        })
    }
}

fn selected(tab: &ThreadTab) -> Option<PermissionId> {
    match selected_decision(tab)? {
        DecisionId::Permission(id) => Some(id),
        DecisionId::Question(_) => None,
    }
}

pub(super) fn selected_decision(tab: &ThreadTab) -> Option<DecisionId> {
    if !tab.running() {
        return None;
    }
    let copy = tab.copy.borrow();
    if !tab.history.is_current(copy.last_seq()) {
        return None;
    }
    tab.conversation
        .decision_shown
        .as_ref()
        .filter(|id| decision_pending(&copy, id))
        .cloned()
        .or_else(|| copy.pending_decisions().into_iter().next())
}

fn decision_pending(copy: &crate::thread::Thread, id: &DecisionId) -> bool {
    match id {
        DecisionId::Permission(id) => copy.pending_permission(id).is_some(),
        DecisionId::Question(id) => copy.pending_question(id).is_some(),
    }
}
