//! Private in-memory answers and the controls that edit them.

use std::collections::BTreeSet;

use avcode_events::{
    Question, QuestionAnswer, QuestionRequest, QuestionResponse, RejectionKind, RequestId,
};
use gpui_kit::component::input::{InputEvent, TextareaState};
use gpui_kit::*;

use super::WorkspaceView;

#[derive(Default)]
pub(crate) struct Field {
    pub(crate) selected: BTreeSet<usize>,
    pub(crate) options: Vec<FocusHandle>,
    pub(crate) text: Option<Entity<TextareaState>>,
    _subscription: Option<Subscription>,
}

impl Field {
    fn new(question: &Question, window: &mut Window, cx: &mut Context<WorkspaceView>) -> Self {
        let text = question.free_text.then(|| {
            cx.new(|cx| {
                TextareaState::new(window, cx)
                    .rows(1)
                    .submit_on_enter(false)
            })
        });
        let subscription = text.as_ref().map(|input| {
            cx.subscribe(input, |view, editor, event, cx| {
                if matches!(event, InputEvent::Change) {
                    view.question_text_changed(&editor, cx);
                }
            })
        });
        Self {
            selected: BTreeSet::new(),
            options: question.options.iter().map(|_| cx.focus_handle()).collect(),
            text,
            _subscription: subscription,
        }
    }

    pub(super) fn choose(&mut self, option: usize, multiple: bool) {
        if multiple {
            if !self.selected.insert(option) {
                self.selected.remove(&option);
            }
        } else {
            self.selected.clear();
            self.selected.insert(option);
        }
    }

    fn response(&self, question: &Question, cx: &App) -> Option<QuestionResponse> {
        let selected = self
            .selected
            .iter()
            .filter_map(|&i| question.options.get(i).map(|option| option.label.clone()))
            .collect::<Vec<_>>();
        let text = self.text.as_ref().and_then(|editor| {
            if !question.multi_select && !selected.is_empty() {
                return None;
            }
            let value = editor.read(cx).value();
            (!value.trim().is_empty()).then(|| value.to_string())
        });
        (!selected.is_empty() || text.is_some()).then(|| QuestionResponse {
            key: question.key.clone(),
            selected,
            text,
        })
    }

    fn has_response(&self, cx: &App) -> bool {
        !self.selected.is_empty()
            || self
                .text
                .as_ref()
                .is_some_and(|editor| !editor.read(cx).value().trim().is_empty())
    }
}

pub(super) enum Delivery {
    Idle,
    Sending(RequestId),
    Invalid,
    NoLongerWaiting,
    Failed,
}

impl Delivery {
    pub(super) fn editable(&self) -> bool {
        matches!(self, Self::Idle | Self::Invalid | Self::Failed)
    }

    pub(super) fn reject(&mut self, receipt: RequestId, kind: RejectionKind) -> bool {
        if !matches!(self, Self::Sending(request) if *request == receipt) {
            return false;
        }
        *self = match kind {
            RejectionKind::InvalidQuestionAnswer => Self::Invalid,
            RejectionKind::QuestionNotWaiting => Self::NoLongerWaiting,
            _ => Self::Failed,
        };
        true
    }

    pub(super) fn notice(&self) -> Option<&'static str> {
        match self {
            Self::Invalid => {
                Some("The harness couldn’t use this answer. Review your choices and try again.")
            }
            Self::NoLongerWaiting => Some("This question is no longer waiting for an answer."),
            Self::Failed => Some("Couldn’t send the answer. Try again."),
            _ => None,
        }
    }
}

pub(super) struct Form {
    pub(super) source: Option<(avcode_events::Seq, bool)>,
    pub(super) fields: Vec<Field>,
    pub(super) actions: [FocusHandle; 2],
    pub(super) page: usize,
    pub(super) delivery: Delivery,
}

impl Form {
    pub(super) fn new(
        request: &QuestionRequest,
        window: &mut Window,
        cx: &mut Context<WorkspaceView>,
    ) -> Self {
        Self {
            fields: request
                .questions
                .iter()
                .map(|question| Field::new(question, window, cx))
                .collect(),
            actions: [cx.focus_handle(), cx.focus_handle()],
            page: 0,
            delivery: Delivery::Idle,
            source: None,
        }
    }

    pub(super) fn complete(&self, request: &QuestionRequest, cx: &App) -> bool {
        let mut answered = false;
        for (field, question) in self.fields.iter().zip(&request.questions) {
            if field.has_response(cx) {
                answered = true;
            } else if question.required {
                return false;
            }
        }
        answered
    }

    pub(super) fn focused_editor(
        &self,
        window: &Window,
        cx: &App,
    ) -> Option<Entity<TextareaState>> {
        self.fields
            .iter()
            .filter_map(|field| field.text.as_ref())
            .find(|editor| editor.read(cx).focus_handle(cx).is_focused(window))
            .cloned()
    }

    pub(super) fn answer(&self, request: &QuestionRequest, cx: &App) -> Option<QuestionAnswer> {
        let mut answers = Vec::new();
        for (field, question) in self.fields.iter().zip(&request.questions) {
            if let Some(answer) = field.response(question, cx) {
                answers.push(answer);
            } else if question.required {
                return None;
            }
        }
        (!answers.is_empty()).then_some(QuestionAnswer::Answered { answers })
    }
}

#[cfg(test)]
mod tests {
    use super::Delivery;
    use avcode_events::{RejectionKind, RequestId};

    #[test]
    fn only_the_matching_rejection_releases_the_answer_lock() {
        for (kind, editable) in [
            (RejectionKind::InvalidQuestionAnswer, true),
            (RejectionKind::QuestionNotWaiting, false),
            (RejectionKind::Storage, true),
        ] {
            let mut delivery = Delivery::Sending(RequestId(2));
            assert!(!delivery.reject(RequestId(1), kind));
            assert!(!delivery.editable());
            assert!(delivery.reject(RequestId(2), kind));
            assert_eq!(delivery.editable(), editable);
            assert!(delivery.notice().is_some());
            assert!(!delivery.reject(RequestId(2), kind));
        }
    }
}
