//! Session-scoped replies received between prompts.

use std::{future::poll_fn, pin::Pin, task::Poll};

use avcode_events::{PermissionOutcome, QuestionOutcome, ThreadEvent};
use serde_json::Value;
use tokio::sync::oneshot;

use crate::driver::{AskedQuestion, IdleDecision, PermissionRequest};
use crate::question_notice::QuestionProblem;

use super::super::{permission, protocol, questions, translate};
use protocol::Id;

const MAX_WAITING: usize = 32;

#[derive(Debug, Default)]
pub(in crate::acp) struct Decisions(Vec<(Id, Pending)>);

#[derive(Debug)]
enum Pending {
    Permission(oneshot::Receiver<PermissionOutcome>),
    Question(questions::Reply, oneshot::Receiver<QuestionOutcome>),
}

pub(in crate::acp) enum Request {
    Ask(Box<IdleDecision>),
    Refuse(Value, Option<Box<ThreadEvent>>),
    Duplicate,
}

impl Decisions {
    pub(in crate::acp) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(in crate::acp) async fn answer(&mut self) -> Value {
        poll_fn(|cx| {
            for (index, (id, pending)) in self.0.iter_mut().enumerate() {
                use std::future::Future as _;
                let message = match pending {
                    Pending::Permission(reply) => {
                        let Poll::Ready(outcome) = Pin::new(reply).poll(cx) else {
                            continue;
                        };
                        protocol::permission_answer(
                            id,
                            &outcome.unwrap_or(PermissionOutcome::Cancelled),
                        )
                    }
                    Pending::Question(_, reply) => {
                        let Poll::Ready(outcome) = Pin::new(reply).poll(cx) else {
                            continue;
                        };
                        let (id, pending) = self.0.swap_remove(index);
                        if let Pending::Question(context, _) = pending {
                            return Poll::Ready(
                                context.message(&id, outcome.unwrap_or(QuestionOutcome::TurnEnded)),
                            );
                        }
                        return Poll::Ready(questions::negative(&id, "cancel"));
                    }
                };
                self.0.swap_remove(index);
                return Poll::Ready(message);
            }
            Poll::Pending
        })
        .await
    }
}

impl Decisions {
    pub(in crate::acp) fn request(
        &mut self,
        (root, translator, subagents): (
            &str,
            &mut translate::Translator,
            &mut translate::native::Subagents,
        ),
        id: Id,
        method: &str,
        params: &Value,
    ) -> Request {
        if self.0.iter().any(|(key, _)| key == &id) {
            return Request::Duplicate;
        }
        let session = translate::native::session_id(params);
        let owned = session.filter(|session| *session == root || subagents.contains(session));
        let subagent = owned.filter(|session| *session != root);
        if (method == protocol::ELICITATION || questions::is_native_choice(params))
            && let Some(session) = owned
        {
            let offer = if self.0.len() >= MAX_WAITING {
                Err(QuestionProblem::OutsideTurn)
            } else if method == protocol::ELICITATION {
                if let Some(problem) = questions::protected(params) {
                    Err(problem)
                } else if params["requestId"].is_null() {
                    questions::offer(params, session, subagent.map(str::to_owned))
                } else {
                    Err(QuestionProblem::OutsideTurn)
                }
            } else {
                questions::native_choice(params, session, subagent.map(str::to_owned))
            };
            return match offer {
                Ok(offer) => {
                    let (reply, answer) = oneshot::channel();
                    let key = id.key();
                    self.0.push((id, Pending::Question(offer.context, answer)));
                    Request::Ask(Box::new(IdleDecision::Question(AskedQuestion {
                        question: offer.question,
                        form: offer.form,
                        key,
                        reply,
                    })))
                }
                Err(problem) => Request::Refuse(
                    negative(&id, method),
                    Some(Box::new(
                        problem.notice("Antigravity", subagent.map(str::to_owned)),
                    )),
                ),
            };
        }
        if method != protocol::PERMISSION || owned.is_none() {
            return Request::Refuse(negative(&id, method), None);
        }
        if self.0.len() >= MAX_WAITING {
            return Request::Refuse(negative(&id, method), Some(Box::new(ThreadEvent::EngineNotice {
                text: "Antigravity asked for another permission after the waiting limit. avcode refused it.".into(),
            })));
        }
        let Some(options) = params["options"].as_array() else {
            return Request::Refuse(protocol::invalid_params(&id), None);
        };
        let translator = match subagent {
            Some(child) => subagents.permission_translator(child),
            None => Some(translator),
        };
        let mut shape = translate::Shape::default();
        let Some((event, tool_call, mut details)) = translator.and_then(|translator| {
            translator.permission_tool(&mut shape, &permission::tool_request(params))
        }) else {
            return Request::Refuse(protocol::invalid_params(&id), None);
        };
        let options = permission::options(options, &mut shape.drift);
        if shape.drift {
            log::debug!(
                "ACP: unknown or invalid late permission fields: {}",
                crate::permission_contract::shape(params)
            );
        }
        details.subagent = subagent.map(str::to_owned);
        let event = match subagent {
            Some(child) => match avcode_events::NativeSubagentItem::from_event(event) {
                Some(item) => ThreadEvent::NativeSubagentEntry {
                    id: child.to_owned(),
                    item,
                    owning_turn_start: None,
                },
                None => return Request::Refuse(negative(&id, method), None),
            },
            None => event,
        };
        let (reply, answer) = oneshot::channel();
        let key = id.key();
        self.0.push((id, Pending::Permission(answer)));
        Request::Ask(Box::new(IdleDecision::Permission(
            Box::new(event),
            PermissionRequest {
                tool_call,
                options,
                reply,
                key: Some(key),
                details,
            },
        )))
    }
}

fn negative(id: &Id, method: &str) -> Value {
    if method == protocol::ELICITATION {
        questions::negative(id, "decline")
    } else {
        permission::cancelled(id)
    }
}
