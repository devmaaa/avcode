//! Tracks the background shell task that owns a Bash call after launch.

use std::collections::HashMap;

use avcode_events::{
    SubagentStatus, ThreadEvent, ToolCallContent, ToolCallId, ToolCallUpdate, ToolStatus,
};
use serde_json::Value;

use crate::claude::task_completion::TaskCompletion;
use crate::thread_log::bounded_harness_id;

use super::{Translation, string, tools::ToolCalls};

const MAX_TASKS: usize = 128;

#[derive(Debug, Default)]
pub(super) struct ShellTasks {
    jobs: HashMap<String, Job>,
}

#[derive(Debug)]
struct Job {
    tool: ToolCallId,
    status: ToolStatus,
}

impl ShellTasks {
    pub(super) fn report(&mut self, frame: &Value, tools: &ToolCalls, out: &mut Translation) {
        let Some(task) = identifier(frame, "task_id") else {
            return;
        };
        if frame["subtype"] == "task_started"
            && frame["task_type"] == "local_bash"
            && let Some(tool) = identifier(frame, "tool_use_id").filter(|tool| tools.is_shell(tool))
        {
            self.register(task, tool);
        }
        if frame["is_backgrounded"] == true || frame["patch"]["is_backgrounded"] == true {
            out.events.extend(self.background(task));
        }
    }

    pub(super) fn roster(&mut self, frame: &Value, out: &mut Translation) {
        let Some(tasks) = frame["tasks"].as_array() else {
            return;
        };
        for task in tasks
            .iter()
            .take(MAX_TASKS)
            .filter_map(|row| identifier(row, "task_id"))
        {
            out.events.extend(self.background(task));
        }
    }

    fn background(&mut self, task: &str) -> Option<ThreadEvent> {
        let job = self.jobs.get_mut(task)?;
        if job.status == ToolStatus::InProgress {
            job.status = ToolStatus::Background;
            return Some(update(job.tool.clone(), job.status));
        }
        None
    }

    pub(super) fn launch_status(
        &mut self,
        block: &Value,
        metadata: &Value,
        tools: &ToolCalls,
    ) -> Option<ToolStatus> {
        let tool = identifier(block, "tool_use_id").filter(|id| tools.is_shell(id))?;
        if block["is_error"] == true {
            return None;
        }
        let reported_task = identifier(metadata, "backgroundTaskId");
        if let Some(task) = reported_task {
            self.register(task, tool);
            if self.jobs.get(task).is_some_and(|job| job.tool.0 == tool) {
                self.background(task);
            }
        }
        self.jobs
            .values()
            .find(|job| job.tool.0 == tool && job.status != ToolStatus::InProgress)
            .map(|job| job.status)
            .or_else(|| reported_task.map(|_| ToolStatus::Unresolved))
    }

    fn register(&mut self, task: &str, tool: &str) {
        if self.jobs.len() == MAX_TASKS
            || self.jobs.contains_key(task)
            || self.jobs.values().any(|job| job.tool.0 == tool)
        {
            return;
        }
        self.jobs.insert(
            task.to_owned(),
            Job {
                tool: ToolCallId::new(tool),
                status: ToolStatus::InProgress,
            },
        );
    }

    pub(super) fn finish(&mut self, task: &TaskCompletion) -> Option<ThreadEvent> {
        let job = self.jobs.get_mut(&task.task)?;
        if task.tool.as_ref().is_some_and(|id| *id != job.tool.0)
            || job.status != ToolStatus::Background
        {
            return None;
        }
        job.status = match task.status {
            SubagentStatus::Completed => ToolStatus::Completed,
            SubagentStatus::Failed => ToolStatus::Failed,
            SubagentStatus::Cancelled => ToolStatus::Stopped,
            _ => return None,
        };
        let mut update = ToolCallUpdate::new(job.tool.clone()).status(job.status);
        let mut content = Vec::new();
        if let Some(summary) = &task.summary {
            content.push(ToolCallContent::Text {
                text: summary.clone(),
            });
        }
        if let Some(code) = task.exit_code {
            content.push(ToolCallContent::Text {
                text: format!("Exit code {code}"),
            });
        }
        if !content.is_empty() {
            update.content = Some(content);
        }
        Some(ThreadEvent::ToolCallUpdate(update))
    }

    pub(super) fn running(&self) -> Vec<ToolCallId> {
        self.jobs
            .values()
            .filter(|job| job.status == ToolStatus::Background)
            .map(|job| job.tool.clone())
            .collect()
    }

    pub(super) fn retain_running(&mut self) {
        self.jobs
            .retain(|_, job| job.status == ToolStatus::Background);
    }

    pub(super) fn disconnect(&mut self) -> Vec<ThreadEvent> {
        std::mem::take(&mut self.jobs)
            .into_values()
            .filter(|job| job.status == ToolStatus::Background)
            .map(|job| update(job.tool, ToolStatus::Unresolved))
            .collect()
    }
}

fn identifier<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    string(value, key).filter(|id| bounded_harness_id(id))
}

fn update(id: ToolCallId, status: ToolStatus) -> ThreadEvent {
    ThreadEvent::ToolCallUpdate(ToolCallUpdate::new(id).status(status))
}
