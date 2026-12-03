//! Native subagent progress. The result of launching an Agent can precede
//! the result of the background task it spawned.

use std::collections::{HashMap, HashSet, VecDeque};

use avcode_events::{NativeTimelineGapReason, SubagentStatus, ThreadEvent, ToolCallId};
use serde_json::Value;

use crate::claude::task_completion::{TaskCompletion, terminal_status};

use super::tools::result_text;
use super::{Notice, Translation, string};

#[derive(Debug, Default)]
pub(super) struct Subagents {
    agents: HashMap<String, Agent>,
    tasks: HashMap<String, String>,
    task_order: VecDeque<String>,
    tool_aliases: HashMap<String, String>,
    background_tasks: HashSet<String>,
    pending_tasks: VecDeque<Value>,
}

#[derive(Debug)]
struct Agent {
    status: SubagentStatus,
    title: Option<String>,
    parent: Option<String>,
    announced: bool,
    background: bool,
}

impl Subagents {
    pub(super) fn retain_known(&mut self) {
        self.agents.retain(|_, agent| agent.announced);
        self.tasks.retain(|_, id| self.agents.contains_key(id));
        self.task_order.retain(|task| self.tasks.contains_key(task));
        self.agents.retain(|id, agent| {
            !agent.work_finished() || self.tasks.values().any(|owner| owner == id)
        });
        self.tool_aliases
            .retain(|_, id| self.agents.contains_key(id));
        self.background_tasks.clear();
        self.pending_tasks.clear();
    }

    pub(super) fn retain_saved_links(&mut self) {
        self.agents
            .retain(|id, _| self.tasks.values().any(|owner| owner == id));
    }

    pub(super) fn announced(&self, id: &str) -> bool {
        self.agents
            .get(self.resolve(id))
            .is_some_and(|agent| agent.announced)
    }

    pub(super) fn unfinished_background(&self) -> Vec<String> {
        self.agents
            .iter()
            .filter(|(_, agent)| agent.background && !agent.work_finished())
            .map(|(id, _)| id.clone())
            .collect()
    }

    pub(super) fn unfinished(&self) -> impl Iterator<Item = &str> {
        self.agents
            .iter()
            .filter(|(_, agent)| !agent.work_finished())
            .map(|(id, _)| id.as_str())
    }

    pub(super) fn finish_background(&mut self, task: TaskCompletion, out: &mut Translation) {
        let Some(id) = self.tasks.get(&task.task).cloned() else {
            return;
        };
        if task.tool.is_some_and(|tool| self.resolve(&tool) != id)
            || !self.agents.get(&id).is_some_and(|agent| agent.background)
        {
            return;
        }
        self.update(&id, task.status, out);
    }

    pub(super) fn announce(
        &mut self,
        id: &str,
        parent: Option<&str>,
        input: &Value,
        out: &mut Translation,
    ) {
        if !self.valid_parent(id, parent) {
            out.notices
                .push(Notice::MissingData("native subagent ancestry"));
            return;
        }
        let new = !self.agents.contains_key(id);
        let agent = self
            .agents
            .entry(id.to_owned())
            .or_insert_with(|| Agent::new(SubagentStatus::Started));
        let title = string(input, "description");
        let changed = (title.is_some() && title != agent.title.as_deref())
            || (parent.is_some() && parent != agent.parent.as_deref());
        agent.announced = true;
        agent.background |= input["run_in_background"] == true;
        if parent.is_some() {
            agent.parent = parent.map(str::to_owned);
        }
        if let Some(title) = title {
            agent.title = Some(title.to_owned());
        }
        if new || changed {
            agent.emit(id, out);
        }
        self.resolve_pending(out);
    }

    fn valid_parent(&self, child: &str, parent: Option<&str>) -> bool {
        if self
            .agents
            .get(child)
            .is_some_and(|agent| agent.announced && agent.parent.as_deref() != parent)
        {
            return false;
        }
        let mut ancestor = parent;
        while let Some(id) = ancestor {
            if id == child {
                return false;
            }
            ancestor = self
                .agents
                .get(id)
                .and_then(|agent| agent.parent.as_deref());
        }
        true
    }

    pub(super) fn progress(&mut self, parent: &str, out: &mut Translation) {
        self.update(parent, SubagentStatus::Running, out);
    }

    pub(super) fn resolve<'a>(&'a self, id: &'a str) -> &'a str {
        self.tool_aliases.get(id).map_or(id, String::as_str)
    }

    pub(super) fn task_owner(&self, task: &str) -> Option<&str> {
        self.tasks
            .get(task)
            .or_else(|| self.agents.get_key_value(task).map(|(key, _)| key))
            .map(String::as_str)
    }

    pub(super) fn tool_result(
        &mut self,
        id: &str,
        failed: bool,
        block: &Value,
        metadata: &Value,
        out: &mut Translation,
    ) {
        let owner = self.resolve(id).to_owned();
        if !self.agents.contains_key(&owner) {
            return;
        }
        if let Some(task) = string(metadata, "agentId").filter(|id| !id.is_empty()) {
            self.bind_task(task, &owner);
            if self.background_tasks.contains(task)
                && let Some(agent) = self.agents.get_mut(&owner)
            {
                agent.background = true;
            }
            self.resolve_pending(out);
        }
        let Some(agent) = self.agents.get_mut(&owner) else {
            return;
        };
        let launch = metadata["status"] == "async_launched"
            || result_text(&block["content"])
                .any(|text| text.trim_start().starts_with("Async agent launched"));
        let status = if failed {
            SubagentStatus::Failed
        } else if launch || agent.background {
            agent.background = true;
            SubagentStatus::Running
        } else {
            SubagentStatus::Completed
        };
        self.update(&owner, status, out);
    }

    pub(super) fn task(
        &mut self,
        frame: &Value,
        session: &str,
        resuming: bool,
        out: &mut Translation,
    ) {
        if frame["task_type"] == "local_bash" {
            return;
        }
        if let Some(id) = self.task_id(frame) {
            if frame["subtype"] == "task_started" {
                self.announce_task(frame, &id, session, resuming, out);
                self.resolve_pending(out);
            }
            self.apply_task(frame, &id, out);
        } else if string(frame, "task_id").is_some() || string(frame, "tool_use_id").is_some() {
            if self.pending_tasks.len() == 64 {
                self.pending_tasks.pop_front();
                out.notices
                    .push(Notice::MissingData("native task ownership"));
            }
            self.pending_tasks.push_back(frame.clone());
        }
    }

    fn announce_task(
        &mut self,
        frame: &Value,
        id: &str,
        session: &str,
        resuming: bool,
        out: &mut Translation,
    ) {
        let task = string(frame, "task_id").filter(|id| crate::thread_log::bounded_harness_id(id));
        let known = self.announced(id);
        if !known && resuming && frame["task_type"] == "local_agent" && !session.is_empty() {
            self.announce(id, super::parent_tool(frame), &Value::Null, out);
            out.events.push(ThreadEvent::NativeTimelineGap {
                id: id.into(),
                reason: NativeTimelineGapReason::MissingTaskHistory,
            });
        }
        if let Some(task) = task
            && let Some(tool) = string(frame, "tool_use_id")
            && self.tasks.get(task).is_some_and(|owner| owner == id)
            && self.resolve(tool) != id
            && let Some(agent) = self.agents.get_mut(id)
        {
            agent.status = SubagentStatus::Started;
        }
        self.remember_task(frame, id);
        if let Some(task) = task
            && self.announced(id)
            && !session.is_empty()
            && frame["session_id"]
                .as_str()
                .is_none_or(|reported| reported == session)
            && self.task_owner(task) == Some(id)
        {
            out.events.push(ThreadEvent::NativeSubagentLinked {
                id: id.into(),
                harness_session: session.into(),
                task: task.into(),
            });
        }
    }

    pub(super) fn restore_agent(
        &mut self,
        id: &str,
        status: SubagentStatus,
        title: Option<String>,
        parent: Option<String>,
    ) {
        self.agents.insert(
            id.into(),
            Agent {
                status,
                title,
                parent,
                announced: true,
                background: false,
            },
        );
    }

    pub(super) fn bind_task(&mut self, task: &str, owner: &str) {
        if !crate::thread_log::bounded_harness_id(task) || self.tasks.contains_key(task) {
            return;
        }
        if self.task_order.len() == 128
            && let Some(oldest) = self.task_order.pop_front()
        {
            self.tasks.remove(&oldest);
        }
        self.task_order.push_back(task.to_owned());
        self.tasks.insert(task.to_owned(), owner.to_owned());
    }

    pub(super) fn background_tasks(&mut self, frame: &Value) {
        let Some(tasks) = frame["tasks"].as_array() else {
            return;
        };
        self.background_tasks = tasks
            .iter()
            .filter(|task| task["task_type"] != "local_bash")
            .filter_map(|task| string(task, "task_id").map(str::to_owned))
            .collect();
        for task in &self.background_tasks {
            if let Some(agent) = self.tasks.get(task).and_then(|id| self.agents.get_mut(id)) {
                agent.background = true;
            }
        }
    }

    fn resolve_pending(&mut self, out: &mut Translation) {
        let pending = std::mem::take(&mut self.pending_tasks);
        // A terminal notice can precede the start that supplies its tool id.
        for frame in &pending {
            if frame["subtype"] == "task_started"
                && let Some(id) = self.task_id(frame)
            {
                self.remember_task(frame, &id);
            }
        }
        for frame in pending {
            if let Some(id) = self.task_id(&frame) {
                self.apply_task(&frame, &id, out);
            } else {
                self.pending_tasks.push_back(frame);
            }
        }
    }

    fn apply_task(&mut self, frame: &Value, id: &str, out: &mut Translation) {
        if frame["patch"]["is_backgrounded"] == true
            && let Some(agent) = self.agents.get_mut(id)
        {
            agent.background = true;
        }
        let status = match string(frame, "subtype") {
            Some("task_started") => {
                self.remember_task(frame, id);
                let agent = self
                    .agents
                    .entry(id.to_owned())
                    .or_insert_with(|| Agent::new(SubagentStatus::Started));
                let title = string(frame, "description")
                    .filter(|description| !description.trim().is_empty());
                let named = agent.title.is_none() && title.is_some();
                if named {
                    agent.title = title.map(str::to_owned);
                }
                let running = !agent.work_finished() && agent.status != SubagentStatus::Running;
                if running {
                    agent.status = SubagentStatus::Running;
                }
                if named || running {
                    agent.emit(id, out);
                }
                return;
            }
            Some("task_progress") => SubagentStatus::Running,
            Some("task_notification" | "task_updated") => {
                match string(frame, "status").or_else(|| string(&frame["patch"], "status")) {
                    Some("running") => SubagentStatus::Running,
                    None if frame["subtype"] == "task_updated" => return,
                    Some(status) if let Some(terminal) = terminal_status(status) => terminal,
                    _ => {
                        out.notices
                            .push(Notice::UnknownMessage("native task status"));
                        return;
                    }
                }
            }
            _ => return,
        };
        self.update(id, status, out);
    }

    fn task_id(&self, frame: &Value) -> Option<String> {
        if let Some(owner) = string(frame, "task_id").and_then(|id| self.tasks.get(id)) {
            return Some(owner.clone());
        }
        let tool = string(frame, "tool_use_id").filter(|id| !id.is_empty())?;
        let tool = self.resolve(tool);
        let is_agent = frame["task_type"] == "local_agent" || frame["subagent_type"].is_string();
        (self.agents.contains_key(tool) || is_agent).then(|| tool.to_owned())
    }

    fn remember_task(&mut self, frame: &Value, id: &str) {
        if let Some(task) = string(frame, "task_id").filter(|id| !id.is_empty()) {
            self.bind_task(task, id);
        }
        if let Some(tool) =
            string(frame, "tool_use_id").filter(|tool| *tool != id && !tool.is_empty())
        {
            if self.tool_aliases.len() == 128 {
                self.tool_aliases.retain(|_, owner| owner != id);
            }
            if self.tool_aliases.len() < 128 {
                self.tool_aliases.insert(tool.to_owned(), id.to_owned());
            }
        }
        if frame["is_backgrounded"] == true
            || string(frame, "task_id").is_some_and(|task| self.background_tasks.contains(task))
        {
            self.agents
                .entry(id.to_owned())
                .or_insert_with(|| Agent::new(SubagentStatus::Started))
                .background = true;
        }
    }

    fn update(&mut self, id: &str, status: SubagentStatus, out: &mut Translation) {
        match self.agents.entry(id.to_owned()) {
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(Agent::new(status)).emit(id, out);
            }
            std::collections::hash_map::Entry::Occupied(mut entry) => {
                let agent = entry.get_mut();
                if agent.status != status && !agent.work_finished() {
                    agent.status = status;
                    agent.emit(id, out);
                }
            }
        }
    }
}

impl Agent {
    fn work_finished(&self) -> bool {
        matches!(
            self.status,
            SubagentStatus::Completed | SubagentStatus::Failed | SubagentStatus::Cancelled
        )
    }

    fn new(status: SubagentStatus) -> Self {
        Self {
            status,
            title: None,
            parent: None,
            announced: false,
            background: false,
        }
    }

    fn emit(&self, id: &str, out: &mut Translation) {
        out.events.push(ThreadEvent::Subagent {
            id: id.to_owned(),
            status: self.status,
            title: self.title.clone(),
            parent: self.parent.clone(),
            tool_call: Some(ToolCallId::new(id)),
        });
    }
}
