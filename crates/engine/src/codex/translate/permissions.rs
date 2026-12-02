//! Identifies permission requests, including those made by native subagents.

use avcode_events::{ThreadEvent, ToolCall, ToolCallContent, ToolKind, ToolStatus};
use serde_json::Value;

use super::super::approval::{self, Approval, Kind};
use super::super::protocol::{self, RequestId};
use super::super::question;
use super::{Action, Activity, Translation, Translator, identity, presentation, tool_id};

impl Activity {
    pub(super) fn completed_message(&mut self, id: &str, item: &Value) -> Translation {
        if item["delivery"] == "async"
            && item["questions"]
                .as_array()
                .is_some_and(|items| !items.is_empty())
        {
            if !self.text.finish_answer(id) {
                return Translation::default();
            }
            let tool = tool_id(&self.thread, &self.turn, id);
            return match super::super::async_questions::Offer::from_item(item, id, tool) {
                Ok(offer) => Translation {
                    async_questions: vec![offer],
                    ..Translation::default()
                },
                Err(problem) => Translation::with(problem.notice("Codex", None)),
            };
        }
        item["text"].as_str().map_or_else(
            || Translation::notice("ignored a completed message without text"),
            |text| self.text.answer(id, text, true),
        )
    }
}

impl Translator {
    pub(super) fn permission(
        &mut self,
        id: RequestId,
        method: &str,
        params: &Value,
    ) -> Translation {
        let kind = Kind::for_request(method, params);
        if matches!(method, question::USER_INPUT | question::ELICITATION)
            && (kind.is_none() || question::protected(method, params).is_some())
        {
            return self.question(id, method, params);
        }
        if let Some((thread, turn)) = self.permission_turn(method, params)
            && let Some(kind) = kind
            && (!matches!(kind, Kind::Command(_))
                || presentation::managed_network_host(params).is_some()
                || params["command"]
                    .as_str()
                    .is_some_and(|command| !command.trim().is_empty()))
        {
            let synthetic_id = format!("permission:{}", id.key());
            let item = identity(params, "itemId")
                .or_else(|| matches!(kind, Kind::McpElicitation).then_some(synthetic_id.as_str()));
            if let Some(item) = item {
                let turn = turn
                    .map(str::to_owned)
                    .unwrap_or_else(|| self.root.turn.clone());
                let scoped =
                    matches!(kind, Kind::Command(_)) && presentation::command_has_scope(params);
                let tool = if scoped {
                    tool_id(thread, &turn, &synthetic_id)
                } else {
                    tool_id(thread, &turn, item)
                };
                let mut result = Translation::default();
                let child = thread != self.root.thread;
                let activity = if child {
                    self.native.activity(thread, &turn)
                } else {
                    Some(&mut self.root)
                };
                if let Some(activity) = activity
                    && let Some((mut update, mut details)) =
                        activity.tools.approval(&tool, params, &kind)
                {
                    if child {
                        details.subagent = Some(thread.to_owned());
                        update.tag(thread);
                    }
                    result.append(update);
                    result.action = Some(Action::Approve(Approval {
                        id,
                        thread: thread.to_owned(),
                        tool,
                        details,
                        kind,
                    }));
                    return result;
                }
            }
        }
        self.decline(&id, method, params)
    }

    pub(in crate::codex) fn permission_turn<'a>(
        &self,
        method: &str,
        params: &'a Value,
    ) -> Option<(&'a str, Option<&'a str>)> {
        let thread = identity(params, "threadId")?;
        let turn = identity(params, "turnId");
        if thread == self.root.thread {
            let standalone =
                method == "mcpServer/elicitation/request" && params["turnId"].is_null();
            return (standalone || turn == Some(self.root.turn.as_str())).then_some((thread, turn));
        }
        self.native
            .owns_turn(thread, turn?)
            .then_some((thread, turn))
    }

    fn decline(&self, id: &RequestId, method: &str, params: &Value) -> Translation {
        let mut result =
            Translation::notice("declined an unsupported or out-of-turn server request");
        if self.permission_turn(method, params).is_none() || identity(params, "itemId").is_none() {
            return self.decline_outside(id, method, params);
        }
        if matches!(method, question::USER_INPUT | question::ELICITATION) {
            return self.decline_question(id, method, params);
        }
        if approval::is_approval(method) {
            let (thread, turn) = self
                .permission_turn(method, params)
                .unwrap_or((&self.root.thread, None));
            let item = format!("declined:{}", id.key());
            let mut call = ToolCall::new(
                tool_id(thread, turn.unwrap_or(&self.root.turn), &item),
                "Codex permission declined",
                ToolKind::Other,
            );
            call.status = ToolStatus::Failed;
            call.content = vec![ToolCallContent::Text {
                text:
                    "Codex asked for permission outside a confirmed tool call. avcode declined it."
                        .into(),
            }];
            let mut tool = Translation::with(ThreadEvent::ToolCall(call));
            if thread != self.root.thread {
                tool.tag(thread);
            }
            result.append(tool);
        }
        result.action = Some(Action::Discard(approval::discard(id, method, params)));
        result
    }

    pub(in crate::codex) fn decline_outside(
        &self,
        id: &RequestId,
        method: &str,
        params: &Value,
    ) -> Translation {
        let item = format!("outside:{}", id.key());
        let mut result = Translation::notice("declined a server request outside the running turn");
        if let Some(event) =
            approval::outside_notice(method, tool_id(&self.root.thread, &self.root.turn, &item))
        {
            result.append(Translation::with(event));
        }
        result.action = Some(Action::Discard(approval::outside_reply(id, method, params)));
        result
    }
}

pub(super) fn withdraw(params: &Value) -> Translation {
    let (Some(id), Some(thread)) = (
        protocol::request_id(&params["requestId"]),
        identity(params, "threadId"),
    ) else {
        return Translation::notice("ignored an incomplete app-server request withdrawal");
    };
    Translation::action(Action::Withdraw {
        id,
        thread: thread.to_owned(),
    })
}
