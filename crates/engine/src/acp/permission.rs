//! ACP permission requests offer only unambiguous, one-time outcomes.

use std::future::{Future, poll_fn};
use std::pin::Pin;
use std::task::Poll;

use avcode_events::{
    NativeSubagentItem, PermissionOption, PermissionOptionId, PermissionOptionKind,
    PermissionOutcome, ThreadEvent,
};
use serde_json::Value;

use crate::driver::{PermissionReply, Turn};

use super::protocol::{self, Id};
use super::translate::{Shape, Translator};

const MAX_PENDING: usize = 32;

#[derive(Default)]
pub(super) struct Pending(Vec<Request>);

struct Request {
    id: Id,
    reply: PermissionReply,
    subagent: Option<String>,
}

impl Pending {
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn contains(&self, id: &Id) -> bool {
        self.0.iter().any(|pending| &pending.id == id)
    }

    pub(super) fn request(
        &mut self,
        turn: &Turn,
        translator: &mut Translator,
        id: Id,
        (params, subagent): (&Value, Option<&str>),
        cancelling: bool,
    ) -> (Option<Value>, bool) {
        if self.contains(&id) {
            // A second reply for the same RPC id could answer the first request.
            return (None, true);
        }
        if cancelling || self.0.len() >= MAX_PENDING {
            return (Some(cancelled(&id)), false);
        }
        let Some(choices) = params["options"].as_array() else {
            return (Some(protocol::invalid_params(&id)), true);
        };
        let mut shape = Shape::default();
        let options = options(choices, &mut shape.drift);
        let Some((event, tool, mut details)) =
            translator.permission_tool(&mut shape, &params["toolCall"])
        else {
            return (Some(protocol::invalid_params(&id)), true);
        };
        details.subagent = subagent.map(str::to_owned);
        if let Some(id) = subagent {
            if let Some(item) = NativeSubagentItem::from_event(event) {
                turn.emit(ThreadEvent::NativeSubagentEntry {
                    owning_turn_start: None,
                    id: id.to_owned(),
                    item,
                });
            }
        } else {
            turn.emit(event);
        }
        let key = id.key();
        let no_options = options.is_empty();
        let reply = turn.request_permission_with_details(tool, options, Some(key.clone()), details);
        if no_options {
            turn.withdraw_permission(key);
            return (Some(cancelled(&id)), shape.drift);
        }
        self.0.push(Request {
            id,
            reply,
            subagent: subagent.map(str::to_owned),
        });
        (None, shape.drift)
    }

    pub(super) async fn answer(&mut self) -> Value {
        let (index, outcome) = poll_fn(|cx| {
            for (index, request) in self.0.iter_mut().enumerate() {
                if let Poll::Ready(outcome) = Pin::new(&mut request.reply).poll(cx) {
                    return Poll::Ready((index, outcome));
                }
            }
            Poll::Pending
        })
        .await;
        let Request { id, .. } = self.0.swap_remove(index);
        protocol::permission_answer(&id, &outcome)
    }

    pub(super) fn withdraw(&mut self, turn: &Turn, id: &Id) -> Option<Value> {
        let index = self.0.iter().position(|pending| &pending.id == id)?;
        let Request { id, .. } = self.0.swap_remove(index);
        turn.withdraw_permission(id.key());
        Some(cancelled(&id))
    }

    pub(super) fn cancel_child(&mut self, turn: &Turn, child: &str) -> Vec<Value> {
        let mut replies = Vec::new();
        self.0.retain(|request| {
            if request.subagent.as_deref() != Some(child) {
                return true;
            }
            turn.withdraw_permission(request.id.key());
            replies.push(cancelled(&request.id));
            false
        });
        replies
    }

    pub(super) fn cancel(&mut self, turn: &Turn) -> impl Iterator<Item = Value> + '_ {
        self.0
            .drain(..)
            .map(|Request { id, .. }| {
                turn.withdraw_permission(id.key());
                cancelled(&id)
            })
            .collect::<Vec<_>>()
            .into_iter()
    }
}

pub(super) fn cancelled(id: &Id) -> Value {
    protocol::permission_answer(id, &PermissionOutcome::Cancelled)
}

pub(super) fn native_question(params: &Value) -> Option<String> {
    let tool = &params["toolCall"];
    if !tool["toolCallId"].as_str()?.starts_with("interaction_") {
        return None;
    }
    let title = tool["title"]
        .as_str()
        .map(str::trim)
        .filter(|title| !title.is_empty())
        .unwrap_or("Choose an answer");
    let mut chars = title.chars();
    let mut question: String = chars.by_ref().take(512).collect();
    if chars.next().is_some() {
        question.push('…');
    }
    Some(question)
}

fn options(choices: &[Value], drift: &mut bool) -> Vec<PermissionOption> {
    use std::collections::HashMap;

    let mut counts = HashMap::new();
    for id in choices
        .iter()
        .filter_map(|choice| choice["optionId"].as_str())
    {
        *counts.entry(id).or_insert(0) += 1;
    }
    choices
        .iter()
        .filter_map(|choice| {
            let Some(id) = choice["optionId"].as_str().filter(|id| !id.is_empty()) else {
                *drift = true;
                return None;
            };
            *drift |= protocol::has_extra(choice, &["optionId", "name", "kind"]);
            if counts[id] != 1 {
                *drift = true;
                return None;
            }
            let kind = match choice["kind"].as_str() {
                Some("allow_once") => PermissionOptionKind::AllowOnce,
                Some("reject_once") => PermissionOptionKind::RejectOnce,
                Some("allow_always" | "reject_always") => return None,
                _ => {
                    *drift = true;
                    return None;
                }
            };
            let label = choice["name"].as_str().map(str::to_owned)?;
            Some(PermissionOption {
                id: PermissionOptionId::new(id),
                label,
                kind,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn persistent_and_ambiguous_options_are_never_offered() {
        let input = [
            json!({"optionId":"yes","name":"Allow","kind":"allow_once"}),
            json!({"optionId":"always","name":"Always allow","kind":"allow_always"}),
            json!({"optionId":"never","name":"Always deny","kind":"reject_always"}),
            json!({"optionId":"duplicate","name":"Deny","kind":"reject_once"}),
            json!({"optionId":"duplicate","name":"Always allow","kind":"allow_always"}),
            json!({"optionId":"no","name":"Deny","kind":"reject_once"}),
            json!({"optionId":"future","name":"Future","kind":"future"}),
        ];
        let mut drift = false;
        let options = options(&input, &mut drift);
        assert!(drift);
        assert_eq!(
            options
                .iter()
                .map(|option| option.id.0.as_str())
                .collect::<Vec<_>>(),
            ["yes", "no"]
        );
    }
}
