//! Routes permission choices from the visible card to the exact engine request.

mod answer;
mod input;
pub(in crate::view) mod placement;
mod state;

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    time::Instant,
};

use avcode_events::{
    Command, PermissionId, PermissionOptionKind, PermissionOutcome, RejectionKind, RequestId,
    ThreadId,
};
use gpui_kit::*;

use crate::permission::allow_rule::Presented;
use crate::theme::scale::{border, column, deck, request_card};

use self::state::{Answers, ThreadCard};
use super::{WorkspaceView, shell::Page};
pub(crate) use crate::permission::allow_rule::SETTLING_TIME;
use crate::thread::questions::DecisionId;
use crate::{composer::permission_card, thread::Item, thread_tab::ThreadTab};
pub(crate) use state::Availability;
pub(super) use state::{DecisionKey, Key};

#[derive(Default)]
pub(super) struct Permissions {
    answers: Answers,
    pub(super) thread: ThreadCard,
    expanded: HashSet<Key>,
    review_scroll: RefCell<HashMap<Key, crate::permission::scroll::ReviewScroll>>,
    focus: HashMap<Key, FocusHandle>,
    redraw: Option<(Instant, Task<()>)>,
    /// Every permission answer sent, for the off-screen checks.
    #[cfg(feature = "snapshots")]
    sent: Vec<PermissionId>,
    #[cfg(feature = "snapshots")]
    key_dispatches: usize,
    #[cfg(feature = "snapshots")]
    wakes: usize,
}

impl WorkspaceView {
    pub(super) fn present_permissions(&mut self, cx: &mut Context<Self>) -> Option<Instant> {
        let now = cx.background_executor().now();
        let previous = self
            .permissions
            .thread
            .value()
            .map(|(key, _, _)| key.clone());
        let active = self
            .visible_thread_index()
            .filter(|&index| self.decision_exposed(&self.tabs[index]));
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
            let previous = self
                .permissions
                .thread
                .value()
                .map(|(key, since, resolved)| (key.clone(), since, resolved));
            self.permissions
                .thread
                .show(next, Some(&tab.info.id), now, |id| {
                    tab.running() && decision_pending(&pending, id)
                });
            if previous
                .as_ref()
                .map(|(key, since, resolved)| (key, *since, *resolved))
                != self.permissions.thread.value()
            {
                tab.conversation.presented.set(None);
            }
        } else {
            if let Some(index) = self.active_index() {
                self.tabs[index].conversation.presented.set(None);
            }
            self.permissions.thread.clear();
            self.dock.measured.clear_front();
        }
        if let Some(previous) = previous
            && self
                .permissions
                .thread
                .value()
                .is_none_or(|(key, _, _)| key != &previous)
            && let DecisionId::Permission(id) = previous.id
            && let Some(scroll) = self
                .permissions
                .review_scroll
                .get_mut()
                .get(&Key::new(&previous.thread, &id))
        {
            scroll.hide();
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
        thread
            .into_iter()
            .chain(attention)
            .filter(|&time| time > now)
            .min()
    }

    pub(super) fn wake_permission_reviews(
        &mut self,
        first: Option<Instant>,
        cx: &mut Context<Self>,
    ) {
        let now = cx.background_executor().now();
        let review = if self.shell.page == Page::Attention {
            self.shell.attention.review_deadline(now)
        } else {
            self.permissions
                .thread
                .value()
                .and_then(|(key, _, resolved)| {
                    let DecisionId::Permission(id) = &key.id else {
                        return None;
                    };
                    if resolved {
                        return None;
                    }
                    let index = self.tab_index(&key.thread)?;
                    self.tabs[index]
                        .permission_presented(id)?
                        .ready_at()
                        .filter(|time| *time > now)
                })
        };
        self.wake_permission_cards(first.into_iter().chain(review).min(), now, cx);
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
                cx.background_executor()
                    .timer(at.saturating_duration_since(now))
                    .await;
                let _ = view.update(cx, |_view, cx| {
                    #[cfg(feature = "snapshots")]
                    {
                        _view.permissions.wakes += 1;
                    }
                    cx.notify();
                });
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
        // A call still loading from history blocks only Allow (the
        // permission rule): refusing works from the request alone.
        let status = if resolved {
            Availability::Resolved
        } else {
            self.permission_availability(&Key::new(&key.thread, id), since, cx)
        };
        let review_width = if tab.native.is_some() {
            width.min(column::WIDTH) - (column::GUTTER + column::CARD_INSET) * 2.
        } else {
            deck::dock_width(width) - (deck::INSET + request_card::TOP_X) * 2.
        };
        let request = Key::new(&key.thread, id);
        let mut scrolls = self.permissions.review_scroll.borrow_mut();
        permission_card::render(
            tab,
            &self.conversation.permission_focus,
            id,
            status,
            (
                review_width - border::EMPHASIS * 2. - border::hairline(window.scale_factor()) * 2.,
                self.permissions.expanded.contains(&request),
                scrolls.entry(request).or_default(),
            ),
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
        #[cfg(feature = "snapshots")]
        {
            self.permissions.key_dispatches += 1;
        }
        if self.selected_permission().is_some() {
            cx.stop_propagation();
            if !event.is_held
                && let Some((command, presented)) = self.permission_command(kind)
            {
                self.answer_permission(command, presented, window, cx);
            }
        }
    }

    pub(in crate::view) fn permission_command(
        &self,
        kind: PermissionOptionKind,
    ) -> Option<(Command, Option<Presented>)> {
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
        let presented = tab.permission_presented(&id);
        Some((
            Command::AnswerPermission {
                thread: tab.info.id.clone(),
                id,
                outcome: PermissionOutcome::Selected { option },
                request: None,
                reviewed_through: None,
            },
            presented,
        ))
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
        kind: RejectionKind,
    ) -> bool {
        let Some(key) = self.permissions.answers.reject(thread, request) else {
            return false;
        };
        let changed = kind == RejectionKind::PermissionReviewChanged;
        let notice = if changed {
            "The request changed. Review the current input before allowing."
        } else {
            "Couldn’t send the permission answer. Try again."
        };
        let index = self.tab_index(&key.thread);
        if changed && let Some(index) = index {
            self.tabs[index].history.lagged();
            self.tabs[index].conversation.presented.set(None);
            self.shell.attention.clear_presentation(&key);
            self.recover_thread(index);
        }
        if self.shell.page == Page::Attention {
            self.shell.notice = Some(notice.into());
        } else if let Some(index) = index {
            self.tabs[index].notice = Some(notice.into());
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
            .review_scroll
            .get_mut()
            .retain(|key, _| &key.thread != thread || pending(&key.permission));
        self.permissions
            .expanded
            .retain(|key| &key.thread != thread || pending(&key.permission));
    }

    pub(super) fn permissions_in_copy(&mut self, index: usize) {
        let tab = &mut self.tabs[index];
        let copy = tab.copy.borrow();
        let revision = copy.permission_revision();
        if revision == tab.conversation.last_pruned_permissions
            || !tab.history.is_current(copy.last_seq())
        {
            return;
        }
        let pending = |id: &PermissionId| {
            copy.permission_position(id).is_none() || copy.pending_permission(id).is_some()
        };
        self.permissions.answers.retain(&tab.info.id, pending);
        self.permissions
            .review_scroll
            .get_mut()
            .retain(|key, _| key.thread != tab.info.id || pending(&key.permission));
        self.permissions
            .expanded
            .retain(|key| key.thread != tab.info.id || pending(&key.permission));
        tab.permission_inputs
            .retain(|id, _| copy.pending_permission(id).is_some());
        tab.conversation.last_pruned_permissions = revision;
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
    let current = tab.history.is_current(copy.last_seq());
    tab.conversation
        .decision_shown
        .as_ref()
        .filter(|id| copy.decision_position(current, id).is_some())
        .cloned()
        .or_else(|| copy.decision_order(current).first().cloned())
}

fn decision_pending(copy: &crate::thread::Thread, id: &DecisionId) -> bool {
    match id {
        DecisionId::Permission(id) => copy.pending_permission(id).is_some(),
        DecisionId::Question(id) => copy.pending_question(id).is_some(),
    }
}

#[cfg(feature = "snapshots")]
impl WorkspaceView {
    pub(crate) fn snapshot_permission_key_dispatches(&self) -> usize {
        self.permissions.key_dispatches
    }

    pub(crate) fn snapshot_permission_command(
        &self,
        kind: PermissionOptionKind,
    ) -> Option<(Command, Option<Presented>)> {
        self.permission_command(kind)
    }

    pub(crate) fn snapshot_permission_wake_pending(&self) -> bool {
        self.permissions.redraw.is_some()
    }

    pub(crate) fn snapshot_decision_is_presented(&self) -> bool {
        self.permissions.thread.value().is_some()
    }

    pub(crate) fn snapshot_decision_presented_at(&self) -> Option<Instant> {
        self.permissions.thread.value().map(|(_, since, _)| since)
    }

    pub(crate) fn snapshot_permission_wakes(&self) -> usize {
        self.permissions.wakes
    }

    pub(crate) fn snapshot_decision_records_inspected(&self) -> Option<usize> {
        Some(
            self.active_tab()?
                .copy
                .borrow()
                .decision_records_inspected(),
        )
    }

    pub(crate) fn snapshot_lag_decision_history(&mut self, cx: &mut Context<Self>) {
        if let Some(index) = self.active_index() {
            self.tabs[index].history.lagged();
            cx.notify();
        }
    }

    pub(crate) fn snapshot_permission_sent(&self, id: &PermissionId) -> bool {
        self.permissions.sent.contains(id)
    }

    pub(crate) fn snapshot_focus_attention_permission(
        &self,
        thread: &ThreadId,
        id: &PermissionId,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(focus) = self.attention_answer_focus(&Key::new(thread, id)) {
            focus.focus(window, cx);
        }
    }

    pub(crate) fn snapshot_open_shelf(&self) -> Option<crate::composer::dock::shelf::Shelf> {
        self.shown_shelf()
    }
}
