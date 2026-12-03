//! Route answers to the question request actually presented in the composer.

use std::collections::HashMap;
use std::time::Instant;

use avcode_events::{
    Command, QuestionAnswer, QuestionId, QuestionRequest, RejectionKind, RequestId, ThreadEvent,
    ThreadId, ThreadLogEntry,
};
use gpui_kit::component::input::TextareaState;
use gpui_kit::*;

use super::WorkspaceView;
use super::permissions::{DecisionKey, SETTLING_TIME};
use crate::composer::question_card;
use crate::thread::questions::DecisionId;
use crate::thread_tab::ThreadTab;

pub(crate) mod form;
mod keyboard;
use form::{Delivery, Form};

#[derive(Default)]
pub(super) struct Questions {
    forms: HashMap<ThreadId, HashMap<QuestionId, Form>>,
}

impl WorkspaceView {
    pub(super) fn prepare_question(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((key, _, false)) = self.permissions.thread.value() else {
            return;
        };
        let DecisionId::Question(id) = &key.id else {
            return;
        };
        let Some(seq) = self.question_sequence(&key.thread, id) else {
            return;
        };
        let request = self.active_tab_question(&key.thread, id);
        let source = (seq, request.is_some());
        if self.questions.get(&key.thread, id).is_some_and(|form| {
            form.source == Some(source)
                || (form.source.is_some_and(|(at, _)| at == seq)
                    && matches!(form.delivery, Delivery::Sending(_)))
        }) {
            return;
        }
        let mut form = Form::new(&request.unwrap_or_default(), window, cx);
        form.source = Some(source);
        self.questions
            .forms
            .entry(key.thread.clone())
            .or_default()
            .insert(id.clone(), form);
    }

    fn active_tab_question(&self, thread: &ThreadId, id: &QuestionId) -> Option<QuestionRequest> {
        if self.active.as_ref() != Some(thread) {
            return None;
        }
        self.waiting_question(thread, id).cloned()
    }

    pub(super) fn draw_question_card(
        &self,
        tab: &ThreadTab,
        (key, since, resolved): (&DecisionKey, Instant, bool),
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let DecisionId::Question(id) = &key.id else {
            return None;
        };
        if resolved {
            return Some(question_card::resolved(cx));
        }
        let form = self.questions.get(&tab.info.id, id)?;
        let copy = tab.copy.borrow();
        let empty = QuestionRequest::default();
        let saved = self.waiting_question(&tab.info.id, id);
        let request = saved.unwrap_or(&empty);
        let owner = request.subagent.as_ref().map(|owner| {
            copy.native
                .get(owner)
                .map_or("Native subagent", |agent| agent.title.as_str())
        });
        let focus = &self.conversation.permission_focus;
        let sending = matches!(form.delivery, Delivery::Sending(_));
        Some(question_card::render(
            &question_card::Card {
                key: (&tab.info.id, id),
                focus,
                asker: self
                    .summary(&tab.info.id)
                    .and_then(|summary| summary.delegated_harness)
                    .map_or_else(
                        || crate::discovery::label(&tab.info.driver),
                        crate::conversation::delegation::harness_label,
                    ),
                request,
                owner,
                count: tab.decisions.order().len(),
                page: tab.decisions.position(&key.id)?,
                step: form.page,
                fields: &form.fields,
                actions: &form.actions,
                sending,
                editable: form.delivery.editable() && !self.conversation.disconnected,
                ready: self.can_send_question(since, cx),
                complete: saved.is_some() && form.complete(request, cx),
                notice: form.delivery.notice().or_else(|| {
                    saved
                        .is_none()
                        .then_some("Question details are unavailable.")
                }),
                field_room: tab.conversation.deck_frame.borrow().room,
                focused: window.focused(cx),
                deck: tab.conversation.deck_frame.borrow().deck,
                key_caps: tab.conversation.deck_frame.borrow().key_caps,
            },
            cx,
        ))
    }

    fn can_send_question(&self, since: Instant, cx: &App) -> bool {
        let now = cx.background_executor().now();
        !self.conversation.disconnected
            && self.menu.is_none()
            && !self.shell_captures_text()
            && !self.dock.measured.settling(now)
            && now.saturating_duration_since(since) >= SETTLING_TIME
    }

    pub(crate) fn submit_question(
        &mut self,
        key: (&ThreadId, &QuestionId),
        decline: bool,
        cx: &mut Context<Self>,
    ) {
        let (thread, id) = key;
        let Some((shown, since, false)) = self.permissions.thread.value() else {
            return;
        };
        if &shown.thread != thread
            || !matches!(&shown.id, DecisionId::Question(current) if current == id)
            || !self.can_send_question(since, cx)
            || !self.decision_is_front(shown)
        {
            return;
        }
        let Some(seq) = self.question_sequence(thread, id) else {
            return;
        };
        let request = self.active_tab_question(thread, id);
        let receipt = self.request_id();
        let Some(form) = self.questions.get_mut(thread, id).filter(|form| {
            form.delivery.editable() && form.source.is_some_and(|(at, _)| at == seq)
        }) else {
            return;
        };
        let answer = if decline {
            Some(QuestionAnswer::Declined)
        } else {
            request
                .as_ref()
                .and_then(|request| form.answer(request, cx))
        };
        let Some(answer) = answer else { return };
        form.delivery = Delivery::Sending(receipt);
        self.send_command(Command::AnswerQuestion {
            thread: thread.clone(),
            id: id.clone(),
            answer,
            request: Some(receipt),
        });
        cx.notify();
    }

    pub(crate) fn choose_question_option(
        &mut self,
        key: (&ThreadId, &QuestionId),
        field: usize,
        option: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(request) = self.shown_question(key) else {
            return;
        };
        let Some(question) = request
            .questions
            .get(field)
            .filter(|question| option < question.options.len())
        else {
            return;
        };
        if let Some(form) = self
            .questions
            .get_mut(key.0, key.1)
            .filter(|form| form.delivery.editable())
            && let Some(field) = form.fields.get_mut(field)
        {
            if !question.multi_select
                && let Some(editor) = field.text.as_ref()
                && editor.read(cx).text().len() > 0
            {
                editor.update(cx, |input, cx| {
                    input.set_value(SharedString::default(), window, cx);
                });
            }
            field.choose(option, question.multi_select);
            cx.notify();
        }
    }

    pub(crate) fn step_question(
        &mut self,
        key: (&ThreadId, &QuestionId),
        back: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(request) = self.shown_question(key) else {
            return;
        };
        let Some(form) = self.questions.get_mut(key.0, key.1) else {
            return;
        };
        form.page = if back {
            form.page.saturating_sub(1)
        } else {
            (form.page + 1).min(request.questions.len().saturating_sub(1))
        };
        self.conversation.permission_focus.focus(window, cx);
        cx.notify();
    }

    fn shown_question(&self, (thread, id): (&ThreadId, &QuestionId)) -> Option<QuestionRequest> {
        let (shown, _, resolved) = self.permissions.thread.value()?;
        if resolved
            || &shown.thread != thread
            || !matches!(&shown.id, DecisionId::Question(current) if current == id)
            || !self.decision_is_front(shown)
        {
            return None;
        }
        self.active_tab_question(thread, id)
    }

    fn question_text_changed(&mut self, editor: &Entity<TextareaState>, cx: &mut Context<Self>) {
        let Some((key, _, false)) = self.permissions.thread.value() else {
            return;
        };
        let DecisionId::Question(id) = &key.id else {
            return;
        };
        let Some(request) = self.active_tab_question(&key.thread, id) else {
            return;
        };
        let Some(form) = self.questions.get_mut(&key.thread, id) else {
            return;
        };
        for (field, question) in form.fields.iter_mut().zip(&request.questions) {
            if field.text.as_ref() == Some(editor)
                && !question.multi_select
                && editor.read(cx).text().len() > 0
            {
                field.selected.clear();
            }
        }
        cx.notify();
    }

    pub(super) fn question_rejected(
        &mut self,
        thread: Option<&ThreadId>,
        receipt: RequestId,
        kind: RejectionKind,
    ) -> bool {
        self.questions
            .forms
            .iter_mut()
            .filter(|(id, _)| thread.is_none_or(|thread| thread == *id))
            .flat_map(|(_, forms)| forms.values_mut())
            .any(|form| form.delivery.reject(receipt, kind))
    }

    pub(super) fn question_entries_applied(
        &mut self,
        thread: &ThreadId,
        entries: &[ThreadLogEntry],
    ) {
        for entry in entries {
            if let ThreadEvent::QuestionResolved { id, .. } = &entry.event {
                self.questions.remove(thread, id);
            }
        }
    }

    #[cfg(feature = "snapshots")]
    pub(crate) fn waiting_question_for_snapshot(&self, thread: &ThreadId, id: &QuestionId) -> bool {
        self.waiting_question(thread, id).is_some()
    }

    #[cfg(feature = "snapshots")]
    pub(crate) fn snapshot_question_text(&self, field: usize) -> Option<Entity<TextareaState>> {
        let (key, _, false) = self.permissions.thread.value()? else {
            return None;
        };
        let DecisionId::Question(id) = &key.id else {
            return None;
        };
        self.questions
            .get(&key.thread, id)?
            .fields
            .get(field)?
            .text
            .clone()
    }

    #[cfg(feature = "snapshots")]
    pub(crate) fn snapshot_question_notice(&self) -> Option<&'static str> {
        let (key, _, false) = self.permissions.thread.value()? else {
            return None;
        };
        let DecisionId::Question(id) = &key.id else {
            return None;
        };
        self.questions.get(&key.thread, id)?.delivery.notice()
    }

    pub(super) fn retain_question_forms(&mut self, summary: &avcode_events::ThreadSummary) {
        let thread = &summary.info.id;
        if let Some(forms) = self.questions.forms.get_mut(thread) {
            forms.retain(|id, form| {
                summary.pending_questions.iter().any(|question| {
                    &question.id == id && form.source.is_some_and(|(seq, _)| seq == question.seq)
                })
            });
            if forms.is_empty() {
                self.questions.forms.remove(thread);
            }
        }
    }

    pub(super) fn forget_questions(&mut self, thread: &ThreadId) {
        self.questions.forms.remove(thread);
        self.forget_question_sources(thread);
    }
}

impl Questions {
    fn get(&self, thread: &ThreadId, id: &QuestionId) -> Option<&Form> {
        self.forms.get(thread)?.get(id)
    }

    fn get_mut(&mut self, thread: &ThreadId, id: &QuestionId) -> Option<&mut Form> {
        self.forms.get_mut(thread)?.get_mut(id)
    }

    fn remove(&mut self, thread: &ThreadId, id: &QuestionId) {
        if let Some(forms) = self.forms.get_mut(thread) {
            forms.remove(id);
            if forms.is_empty() {
                self.forms.remove(thread);
            }
        }
    }
}
