//! Routes native thread traffic after proving ancestry from the active root.

use std::collections::{HashMap, HashSet, VecDeque};

use avcode_events::{NativeSubagentItem, SubagentStatus, ThreadEvent, ToolCallId};
use serde_json::Value;

use super::{Activity, Translation, Translator, activity_turn, identity, permissions, tool_id};

const PENDING_FRAMES: usize = 128;
const PENDING_BYTES: usize = 1024 * 1024;

#[derive(Default)]
pub(super) struct Native {
    children: HashMap<String, Child>,
    pending: VecDeque<Pending>,
    bytes: usize,
}

struct Child {
    parent: Option<String>,
    call: Option<ToolCallId>,
    title: Option<String>,
    status: SubagentStatus,
    current_turn: Option<String>,
    turns: HashMap<String, ChildTurn>,
}

struct ChildTurn {
    activity: Activity,
    completed: HashSet<String>,
}

struct Pending {
    method: String,
    params: Value,
    bytes: usize,
}

#[derive(Default)]
struct Metadata<'a> {
    call: Option<ToolCallId>,
    title: Option<&'a str>,
}

mod late;

impl Translator {
    pub(super) fn route(&mut self, method: &str, params: &Value) -> Translation {
        if method == "serverRequest/resolved" {
            return permissions::withdraw(params);
        }
        let mut out = self.route_one(method, params);
        self.drain_native(&mut out);
        if out.action.is_some() && !self.native.pending.is_empty() {
            out.notice = out
                .notice
                .or(Some("ignored child traffic without established ancestry"));
        }
        out
    }

    pub(super) fn drain_native(&mut self, out: &mut Translation) {
        while let Some(pending) = self.native.next_ready(&self.root.thread) {
            out.append(self.route_one(&pending.method, &pending.params));
        }
    }

    fn route_one(&mut self, method: &str, params: &Value) -> Translation {
        if method == "account/rateLimits/updated" {
            return self.root.rate_limits(params);
        }
        if method == "thread/started" {
            return self.thread_started(params);
        }
        if method == super::super::startup::METHOD {
            if identity(params, "threadId") == Some(self.root.thread.as_str())
                && params["status"] == "failed"
            {
                return self.root.mcp_startup_failed(params);
            }
            return Translation::default();
        }
        let Some(thread) = identity(params, "threadId") else {
            if child_method(method) {
                return Translation::notice("ignored a notification without a thread id");
            }
            return Translation::notice("ignored a notification without routing ids");
        };
        if thread == self.root.thread {
            if method == "hook/completed"
                && params["turnId"].is_null()
                && params["run"]["eventName"] == "sessionStart"
            {
                return self.root.notification(method, params);
            }
            if !self.root.owns(params) {
                return if activity_turn(params).is_none() && child_method(method) {
                    Translation::notice("ignored a notification without a turn id")
                } else {
                    Translation::default()
                };
            }
            let mut out = self.root.notification(method, params);
            if let Some(turn) = activity_turn(params) {
                self.collaboration(thread, turn, method, params, &mut out);
            }
            return out;
        }
        if !child_method(method) {
            return Translation::notice("ignored an unsupported child notification");
        }
        let Some(turn) = activity_turn(params) else {
            return Translation::notice("ignored a child notification without a turn id");
        };
        let Some(child) = self.native.children.get_mut(thread) else {
            return self.native.hold(method, params);
        };
        let mut out = child.notification(&self.root.thread, thread, turn, method, params);
        self.collaboration(thread, turn, method, params, &mut out);
        out
    }

    fn thread_started(&mut self, params: &Value) -> Translation {
        let thread = &params["thread"];
        let Some(id) = identity(thread, "id").filter(|id| *id != self.root.thread) else {
            return Translation::default();
        };
        let Ok(Some(parent)) = thread_parent(thread) else {
            return Translation::notice(
                "ignored a thread start without consistent native ancestry",
            );
        };
        if id == parent {
            return Translation::notice("ignored a child that names itself as its parent");
        }
        if !self.native.anchored(&self.root.thread, parent) {
            return self.native.hold("thread/started", params);
        }
        let title = identity(thread, "agentNickname").or_else(|| identity(thread, "agentRole"));
        let mut out = Translation::default();
        self.native.register(
            &self.root.thread,
            id,
            parent,
            Metadata {
                title,
                ..Metadata::default()
            },
            &mut out,
        );
        out
    }

    fn collaboration(
        &mut self,
        sender: &str,
        turn: &str,
        method: &str,
        params: &Value,
        out: &mut Translation,
    ) {
        let item = &params["item"];
        if !self.native.anchored(&self.root.thread, sender) {
            return;
        }
        if method == "turn/completed" {
            for item in params["turn"]["items"].as_array().into_iter().flatten() {
                if item["type"] == "subAgentActivity" {
                    self.native_activity(sender, item, out);
                }
            }
        }
        if !matches!(method, "item/started" | "item/completed") {
            return;
        }
        if item["type"] == "subAgentActivity" {
            self.native_activity(sender, item, out);
            return;
        }
        if !matches!(
            item["type"].as_str(),
            Some("collabAgentToolCall" | "collab_agent_tool_call")
        ) || identity(item, "senderThreadId") != Some(sender)
        {
            return;
        }
        let Some(call) = identity(item, "id") else {
            return;
        };
        for child in collaboration_receivers(item) {
            if matches!(item["tool"].as_str(), Some("spawnAgent" | "spawn_agent"))
                && !matches!(item["status"].as_str(), Some("failed" | "errored"))
            {
                let meta = Metadata {
                    call: Some(tool_id(sender, turn, call)),
                    ..Metadata::default()
                };
                self.native
                    .register(&self.root.thread, child, sender, meta, out);
            }
            if let Some(status) = collab_status(&item["agentsStates"][child])
                && let Some(agent) = self.native.children.get_mut(child)
                && agent.parent.as_deref() == Some(sender)
            {
                agent.observe_collaboration(&self.root.thread, child, status, out);
            }
        }
    }

    fn native_activity(&mut self, sender: &str, item: &Value, out: &mut Translation) {
        let Some(child) = identity(item, "agentThreadId") else {
            return;
        };
        match item["kind"].as_str() {
            Some("started") => {
                let title = identity(item, "agentPath").and_then(|path| path.rsplit('/').next());
                self.native.register(
                    &self.root.thread,
                    child,
                    sender,
                    Metadata {
                        title,
                        ..Metadata::default()
                    },
                    out,
                );
            }
            Some("interrupted") => {
                if let Some(agent) = self.native.children.get_mut(child)
                    && agent.parent.as_deref() == Some(sender)
                {
                    agent.interrupt(&self.root.thread, child, out);
                }
            }
            Some("interacted") => {}
            Some("completed") => {
                if let Some(agent) = self.native.children.get_mut(child)
                    && agent.parent.as_deref() == Some(sender)
                {
                    agent.observe_collaboration(
                        &self.root.thread,
                        child,
                        SubagentStatus::Completed,
                        out,
                    );
                }
            }
            _ => out.notice = Some("ignored an unknown native subagent activity"),
        }
    }
}

impl Native {
    fn anchored(&self, root: &str, id: &str) -> bool {
        id == root
            || self
                .children
                .get(id)
                .is_some_and(|child| child.parent.is_some())
    }

    fn register(
        &mut self,
        root: &str,
        id: &str,
        parent: &str,
        meta: Metadata<'_>,
        out: &mut Translation,
    ) {
        if id.trim().is_empty() || id == parent || id == root {
            return;
        }
        let agent = self
            .children
            .entry(id.to_owned())
            .or_insert_with(Child::new);
        if agent.parent.as_deref().is_some_and(|old| old != parent) {
            out.notice = Some("ignored conflicting native subagent ancestry");
            return;
        }
        let new_parent = agent.parent.is_none();
        let new_call = agent.call.is_none() && meta.call.is_some();
        let new_title = meta.title.is_some() && agent.title.as_deref() != meta.title;
        if new_parent {
            agent.parent = Some(parent.to_owned());
        }
        if new_call {
            agent.call = meta.call;
        }
        if new_title {
            agent.title = meta.title.map(str::to_owned);
        }
        if new_parent || new_call || new_title {
            agent.emit(root, id, out);
        }
    }

    pub(super) fn owns_turn(&self, id: &str, turn: &str) -> bool {
        self.children.get(id).is_some_and(|child| {
            child.parent.is_some()
                && child.status != SubagentStatus::Cancelled
                && child
                    .current_turn
                    .as_deref()
                    .is_none_or(|current| current == turn)
        })
    }

    pub(super) fn activity(&mut self, id: &str, turn: &str) -> Option<&mut Activity> {
        Some(&mut self.children.get_mut(id)?.activity(id, turn).activity)
    }

    fn hold(&mut self, method: &str, params: &Value) -> Translation {
        let bytes = method.len() + params.to_string().len();
        if self.pending.len() >= PENDING_FRAMES || self.bytes + bytes > PENDING_BYTES {
            return Translation::notice("native subagent backlog full");
        }
        self.pending.push_back(Pending {
            method: method.to_owned(),
            params: params.clone(),
            bytes,
        });
        self.bytes += bytes;
        Translation::default()
    }

    fn next_ready(&mut self, root: &str) -> Option<Pending> {
        let index = self.pending.iter().position(|pending| {
            if pending.method == "thread/started" {
                return thread_parent(&pending.params["thread"])
                    .is_ok_and(|parent| parent.is_some_and(|id| self.anchored(root, id)));
            }
            identity(&pending.params, "threadId").is_some_and(|id| self.children.contains_key(id))
        })?;
        let pending = self.pending.remove(index)?;
        self.bytes -= pending.bytes;
        Some(pending)
    }
}

impl Child {
    fn new() -> Self {
        Self {
            parent: None,
            call: None,
            title: None,
            status: SubagentStatus::Started,
            current_turn: None,
            turns: HashMap::new(),
        }
    }

    fn activity(&mut self, id: &str, turn: &str) -> &mut ChildTurn {
        if !self.turns.contains_key(turn) {
            self.current_turn = Some(turn.to_owned());
        }
        self.turns
            .entry(turn.to_owned())
            .or_insert_with(|| ChildTurn {
                activity: Activity::new(id.to_owned(), turn.to_owned()),
                completed: HashSet::new(),
            })
    }

    fn notification(
        &mut self,
        root: &str,
        id: &str,
        turn: &str,
        method: &str,
        params: &Value,
    ) -> Translation {
        let new_turn = !self.turns.contains_key(turn);
        let interrupted_turn = !new_turn
            && self.current_turn.as_deref() == Some(turn)
            && self.status == SubagentStatus::Cancelled;
        if interrupted_turn && matches!(method, "turn/started" | "item/started") {
            return Translation::default();
        }
        let activity = self.activity(id, turn);
        let mut out = activity.notification(method, params);
        let mut result = Translation {
            notice: out.notice,
            ..Translation::default()
        };
        if !interrupted_turn && self.current_turn.as_deref() == Some(turn) {
            let status = match method {
                "turn/completed" => turn_status(&params["turn"]),
                "turn/started" => Some(SubagentStatus::Running),
                _ if !out.events.is_empty()
                    && (new_turn || self.status == SubagentStatus::Started) =>
                {
                    Some(SubagentStatus::Running)
                }
                _ => None,
            };
            if let Some(status) = status {
                self.set_status(root, id, status, &mut result);
            }
        }
        out.tag(id);
        for _ in out.async_questions.drain(..) {
            out.events.push(
                crate::question_notice::QuestionProblem::OutsideTurn
                    .notice("Codex", Some(id.into())),
            );
        }
        result.append(out);
        result
    }

    fn set_status(&mut self, root: &str, id: &str, status: SubagentStatus, out: &mut Translation) {
        if status != self.status {
            self.status = status;
            self.emit(root, id, out);
        }
    }

    fn interrupt(&mut self, root: &str, id: &str, out: &mut Translation) {
        self.observe_collaboration(root, id, SubagentStatus::Cancelled, out);
        if self.status == SubagentStatus::Cancelled {
            out.interrupted_children.push(id.to_owned());
            if let Some(turn) = self
                .current_turn
                .as_ref()
                .and_then(|turn| self.turns.get_mut(turn))
            {
                let mut stopped = turn
                    .activity
                    .tools
                    .finish(avcode_events::ToolStatus::Stopped);
                stopped.tag(id);
                out.append(stopped);
            }
        }
    }

    fn observe_collaboration(
        &mut self,
        root: &str,
        id: &str,
        status: SubagentStatus,
        out: &mut Translation,
    ) {
        // A collaboration item can carry a snapshot from before the child's
        // own completion. A new child turn will report its own running state.
        if self.current_turn.is_some()
            && matches!(
                self.status,
                SubagentStatus::Completed | SubagentStatus::Failed | SubagentStatus::Cancelled
            )
        {
            return;
        }
        self.set_status(root, id, status, out);
    }

    fn emit(&self, root: &str, id: &str, out: &mut Translation) {
        out.events.push(ThreadEvent::Subagent {
            id: id.to_owned(),
            status: self.status,
            title: self.title.clone(),
            parent: self
                .parent
                .as_ref()
                .filter(|id| id.as_str() != root)
                .cloned(),
            tool_call: self.call.clone(),
        });
    }
}

impl ChildTurn {
    fn notification(&mut self, method: &str, params: &Value) -> Translation {
        match method {
            "item/commandExecution/outputDelta" if !params["delta"].is_string() => {
                Translation::notice("ignored an invalid child command output delta")
            }
            "item/completed" => self.complete_item(&params["item"]),
            "turn/completed" if turn_status(&params["turn"]).is_some() => {
                let mut out = Translation::default();
                for item in params["turn"]["items"].as_array().into_iter().flatten() {
                    out.append(self.complete_item(item));
                }
                out.append(self.activity.text.finish());
                let reason = if params["turn"]["status"] == "interrupted" {
                    avcode_events::StopReason::Cancelled
                } else {
                    avcode_events::StopReason::Completed
                };
                out.append(
                    self.activity
                        .tools
                        .finish(crate::tool_settlement::status_on_end(reason)),
                );
                out
            }
            _ => self.activity.notification(method, params),
        }
    }

    fn complete_item(&mut self, item: &Value) -> Translation {
        if identity(item, "id").is_some_and(|id| self.completed.contains(id)) {
            return Translation::default();
        }
        if item["type"] == "agentMessage" && !item["text"].is_string() {
            return Translation::notice("ignored a completed child message without text");
        }
        let out = self.activity.item(item, true);
        if out.notice.is_none()
            && let Some(id) = identity(item, "id")
        {
            self.completed.insert(id.to_owned());
        }
        out
    }
}

impl Translation {
    pub(super) fn tag(&mut self, id: &str) {
        self.events = std::mem::take(&mut self.events)
            .into_iter()
            .filter_map(|event| match event {
                notice @ ThreadEvent::EngineNotice { .. } => Some(notice),
                event => NativeSubagentItem::from_event(event).map(|item| {
                    ThreadEvent::NativeSubagentEntry {
                        owning_turn_start: None,
                        id: id.to_owned(),
                        item,
                    }
                }),
            })
            .collect();
    }
}

pub(super) fn child_method(method: &str) -> bool {
    method.starts_with("item/")
        || matches!(
            method,
            "turn/started"
                | "turn/completed"
                | "turn/plan/updated"
                | "thread/compacted"
                | "hook/completed"
                | "error"
        )
}

fn collaboration_receivers(item: &Value) -> Vec<&str> {
    if let Some(receivers) = item["receiverThreadIds"]
        .as_array()
        .filter(|receivers| !receivers.is_empty())
    {
        return receivers.iter().filter_map(Value::as_str).collect();
    }
    item["agentsStates"]
        .as_object()
        .into_iter()
        .flat_map(|states| states.keys().map(String::as_str))
        .collect()
}

fn thread_parent(thread: &Value) -> Result<Option<&str>, ()> {
    let direct = identity(thread, "parentThreadId");
    let source = identity(
        &thread["source"]["subAgent"]["thread_spawn"],
        "parent_thread_id",
    );
    if direct.is_some() && source.is_some() && direct != source {
        return Err(());
    }
    Ok(direct.or(source))
}

fn turn_status(turn: &Value) -> Option<SubagentStatus> {
    Some(match turn["status"].as_str()? {
        "completed" => SubagentStatus::Completed,
        "interrupted" => SubagentStatus::Cancelled,
        "failed" => SubagentStatus::Failed,
        "inProgress" => return None,
        _ => SubagentStatus::Unknown,
    })
}

fn collab_status(state: &Value) -> Option<SubagentStatus> {
    Some(match state["status"].as_str()? {
        "pendingInit" => SubagentStatus::Started,
        "running" => SubagentStatus::Running,
        "interrupted" => SubagentStatus::Cancelled,
        "completed" => SubagentStatus::Completed,
        "errored" => SubagentStatus::Failed,
        "shutdown" | "notFound" => SubagentStatus::Unknown,
        _ => return None,
    })
}
