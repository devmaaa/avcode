//! Matches durable question resolutions back to requests on a driver's wire.

use std::future::{Future, poll_fn};
use std::pin::Pin;
use std::task::Poll;

use avcode_events::{QuestionOutcome, QuestionRequest};
use tokio::sync::oneshot;

use crate::driver::Turn;
use crate::question_form::QuestionForm;

pub(crate) struct QuestionOffer<C> {
    pub(crate) question: QuestionRequest,
    pub(crate) form: Option<QuestionForm>,
    pub(crate) context: C,
}

struct Pending<K, C> {
    id: K,
    key: String,
    context: C,
    reply: oneshot::Receiver<QuestionOutcome>,
}

type Reply<K, C> = (K, C, QuestionOutcome);

pub(crate) struct QuestionReplies<K, C>(Vec<Pending<K, C>>);

impl<K, C> Default for QuestionReplies<K, C> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<K: Eq, C> QuestionReplies<K, C> {
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn is_full(&self) -> bool {
        self.0.len() >= 32
    }

    pub(crate) fn context(&self, id: &K) -> Option<&C> {
        self.0
            .iter()
            .find(|pending| &pending.id == id)
            .map(|pending| &pending.context)
    }

    pub(crate) fn ask(&mut self, turn: &Turn, id: K, key: String, offer: QuestionOffer<C>) {
        self.0.push(Pending {
            id,
            reply: turn.ask_question(key.clone(), offer.question, offer.form),
            key,
            context: offer.context,
        });
    }

    pub(crate) fn withdraw(&self, turn: &Turn, id: &K) {
        if let Some(pending) = self.0.iter().find(|pending| &pending.id == id) {
            turn.withdraw_question(pending.key.clone());
        }
    }

    pub(crate) fn withdraw_matching(&self, turn: &Turn, matches: impl Fn(&C) -> bool) {
        for pending in self.0.iter().filter(|pending| matches(&pending.context)) {
            turn.withdraw_question(pending.key.clone());
        }
    }

    pub(crate) fn remove_matching(
        &mut self,
        turn: &Turn,
        matches: impl Fn(&C) -> bool,
    ) -> Vec<(K, C)> {
        self.0
            .extract_if(.., |pending| matches(&pending.context))
            .map(|pending| {
                turn.withdraw_question(pending.key);
                (pending.id, pending.context)
            })
            .collect()
    }

    pub(crate) async fn next(&mut self) -> Reply<K, C> {
        poll_fn(|cx| {
            let answered =
                self.0.iter_mut().enumerate().find_map(|(index, pending)| {
                    match Pin::new(&mut pending.reply).poll(cx) {
                        Poll::Ready(reply) => {
                            Some((index, reply.unwrap_or(QuestionOutcome::TurnEnded)))
                        }
                        Poll::Pending => None,
                    }
                });
            let Some((index, outcome)) = answered else {
                return Poll::Pending;
            };
            let pending = self.0.remove(index);
            Poll::Ready((pending.id, pending.context, outcome))
        })
        .await
    }

    pub(crate) async fn end(&mut self, turn: &Turn) -> Vec<Reply<K, C>> {
        if self.0.is_empty() {
            return Vec::new();
        }
        turn.end_questions().await;
        self.0
            .drain(..)
            .map(|mut pending| {
                let outcome = pending
                    .reply
                    .try_recv()
                    .unwrap_or(QuestionOutcome::TurnEnded);
                (pending.id, pending.context, outcome)
            })
            .collect()
    }
}
