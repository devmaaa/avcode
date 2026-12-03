//! Identifies permission requests, including those made by native subagents.

use avcode_events::{
    PermissionIssue, ThreadEvent, ToolCall, ToolCallContent, ToolCallId, ToolKind, ToolStatus,
};
use serde_json::Value;

use super::super::approval::{self, Approval, Kind, mcp};
use super::super::protocol::{self, RequestId};
use super::super::question;
use super::{Action, Activity, McpStart, Translation, Translator, identity, presentation, tool_id};

enum Binding {
    Ready(ToolCallId),
    Waiting(Box<mcp::Waiting>),
    Blocked(PermissionIssue),
}

impl Activity {
    fn bind_mcp(&mut self, params: &Value, kind: &Kind, addressed: &ToolCallId) -> Binding {
        let request = match mcp::Request::from_callback(params, kind, addressed) {
            Ok(request) => request,
            Err(issue) => return Binding::Blocked(issue),
        };
        match self.tools.matching_mcp(&request) {
            Ok(Some(id)) if self.tools.claim_mcp(&id) => Binding::Ready(id),
            Ok(None) => Binding::Waiting(Box::new(mcp::Waiting {
                turn: self.turn.clone(),
                request,
            })),
            Ok(Some(_)) => Binding::Blocked(PermissionIssue::MissingToolCall),
            Err(issue) => Binding::Blocked(issue),
        }
    }

    fn approval(
        &mut self,
        id: RequestId,
        params: &Value,
        kind: Kind,
        (placeholder, child): (ToolCallId, bool),
        (inherited, is_scoped_to_turn): (bool, bool),
    ) -> Translation {
        let binding = if kind.is_mcp() && is_scoped_to_turn {
            self.bind_mcp(params, &kind, &placeholder)
        } else {
            Binding::Blocked(PermissionIssue::MissingToolCall)
        };
        let (tool, issue, waiting_mcp) = match binding {
            Binding::Ready(tool) => (tool, None, None),
            Binding::Waiting(waiting) => (
                placeholder,
                Some(PermissionIssue::MissingToolCall),
                Some(waiting),
            ),
            Binding::Blocked(issue) => (placeholder, Some(issue), None),
        };
        let (mut result, mut details) = self.tools.approval(&tool, params, &kind, inherited, issue);
        if waiting_mcp.is_some() {
            details = details.review_note("Waiting for the harness to report this tool call.");
        }
        if child {
            details.subagent = Some(self.thread.clone());
            result.tag(&self.thread);
        }
        if let Some(avcode_events::PermissionTarget::Review {
            description: avcode_events::PermissionDescription::Undescribed { .. },
            ..
        }) = &details.target
        {
            result.notice = Some("undescribed app-server permission request");
        } else if approval::contract::request_extras(&kind, params, true)
            .as_object()
            .is_some_and(|fields| !fields.is_empty())
        {
            result.notice = Some("extra app-server permission fields");
        }
        result.action = Some(Action::Approve(Approval {
            id,
            thread: self.thread.clone(),
            tool,
            details,
            kind,
            waiting_mcp,
        }));
        result
    }

    pub(super) fn completed_message(&mut self, id: &str, item: &Value) -> Translation {
        if item["delivery"] == "async" {
            use super::super::async_questions::{Offer, Update};
            let repeated = !self.text.finish_answer(id);
            let tool = tool_id(&self.thread, &self.turn, id);
            return match Offer::from_item(item, id, tool) {
                Ok(offer) => Translation {
                    async_questions: vec![Update::Offer { offer, repeated }],
                    ..Translation::default()
                },
                Err(problem) => Translation {
                    async_questions: vec![Update::Withdraw(id.into())],
                    ..Translation::with(problem.notice("Codex", None))
                },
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
        let inherited_folder = self.inherited_working_folder(method, params);
        let inherited = inherited_folder.is_some();
        let mut resolved;
        let params = if let Some(folder) = inherited_folder {
            resolved = params.clone();
            resolved["cwd"] = Value::String(folder.to_owned());
            &resolved
        } else {
            params
        };
        let kind = Kind::for_request(method, params);
        if kind.is_none() && approval::looks_like_mcp_approval(method, params) {
            return self.decline(&id, method, params);
        }
        if matches!(method, question::USER_INPUT | question::ELICITATION)
            && (kind.is_none() || question::protected(method, params).is_some())
        {
            return self.question(id, method, params);
        }
        let (Some((thread, turn)), Some(kind)) = (self.permission_turn(method, params), kind)
        else {
            return self.decline(&id, method, params);
        };
        let synthetic_id = format!("permission:{}", id.key());
        let item = identity(params, "itemId")
            .or_else(|| matches!(kind, Kind::McpElicitation).then_some(synthetic_id.as_str()));
        let Some(item) = item else {
            return self.decline(&id, method, params);
        };
        let item = if matches!(kind, Kind::McpElicitation)
            || (matches!(kind, Kind::Command(_)) && presentation::command_has_scope(params))
        {
            &synthetic_id
        } else {
            item
        };
        let is_scoped_to_turn = turn.is_some();
        let turn = turn
            .map(str::to_owned)
            .unwrap_or_else(|| self.root.turn.clone());
        let tool = tool_id(thread, &turn, item);
        let child = thread != self.root.thread;
        let activity = if child {
            self.native.activity(thread, &turn)
        } else {
            Some(&mut self.root)
        };
        if let Some(activity) = activity {
            return activity.approval(
                id,
                params,
                kind,
                (tool, child),
                (inherited, is_scoped_to_turn),
            );
        }
        self.decline(&id, method, params)
    }

    pub(in crate::codex) fn bind_started_mcp<'a>(
        &mut self,
        start: &McpStart,
        waiting: impl Iterator<Item = (&'a RequestId, &'a mut Option<Box<mcp::Waiting>>)>,
    ) -> Option<(RequestId, crate::driver::PermissionDetails)> {
        let child = start.thread != self.root.thread;
        let activity = if child {
            if !self.native.owns_turn(&start.thread, &start.turn) {
                return None;
            }
            self.native.activity(&start.thread, &start.turn)?
        } else {
            if self.root.turn != start.turn {
                return None;
            }
            &mut self.root
        };
        let tools = &mut activity.tools;
        let mut matching = waiting.filter(|(_, candidate)| {
            candidate.as_ref().is_some_and(|candidate| {
                tools
                    .matching_mcp(&candidate.request)
                    .ok()
                    .flatten()
                    .as_ref()
                    == Some(&start.tool)
            })
        });
        let (id, candidate) = matching.next()?;
        if let Some((_, other)) = matching.next() {
            // Neither callback can identify this start. A later call of the
            // same server cannot resolve the ambiguity between them.
            *candidate = None;
            *other = None;
            for (_, remaining) in matching {
                *remaining = None;
            }
            return None;
        }
        let waiting = candidate.take()?;
        let mut details = tools
            .mcp_details(&start.tool)?
            .review_extras(&waiting.request.extras);
        if !tools.claim_mcp(&start.tool) {
            return None;
        }
        details.subagent = child.then(|| start.thread.clone());
        Some((id.clone(), details))
    }

    fn inherited_working_folder(&self, method: &str, params: &Value) -> Option<&str> {
        (params.get("cwd").is_none()
            && approval::contract::command_extras(params, false)
                .as_object()
                .is_some_and(serde_json::Map::is_empty)
            && params["threadId"] == self.root.thread
            && (params["environmentId"].is_null() || params["environmentId"] == "local")
            && crate::permission_contract::text(&params["command"])
            && method == "item/commandExecution/requestApproval")
            .then_some(self.working_folder.as_deref())
            .flatten()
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
