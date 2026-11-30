//! Successful plan tools update the thread's current plan.

use std::collections::BTreeMap;

use avcode_events::{PlanEntry, PlanEntryStatus, ThreadEvent};
use serde_json::Value;

use super::{Translation, string, tools::result_text};

const MAX_TASKS: usize = 1024;
const MAX_TASK_LABEL: usize = 1024;

#[derive(Debug, Default)]
pub(in crate::claude) struct Plan {
    tasks: BTreeMap<String, PlanEntry>,
}

impl Plan {
    pub(super) fn apply(
        &mut self,
        name: &str,
        input: &Value,
        content: &Value,
        metadata: &Value,
        out: &mut Translation,
    ) {
        let entries = match name {
            "TodoWrite" => input["todos"].as_array().map(|todos| {
                todos
                    .iter()
                    .take(MAX_TASKS)
                    .filter_map(|todo| entry(todo, "content"))
                    .collect()
            }),
            "TaskCreate" => self.create(content, metadata).then(|| self.entries()),
            "TaskUpdate" => self
                .update(input, content, metadata)
                .then(|| self.entries()),
            "TaskList" => self.load(metadata).then(|| self.entries()),
            _ => None,
        };
        if let Some(entries) = entries {
            out.events.push(ThreadEvent::Plan { entries });
        }
    }

    fn entries(&self) -> Vec<PlanEntry> {
        self.tasks.values().cloned().collect()
    }

    fn create(&mut self, content: &Value, metadata: &Value) -> bool {
        if let Some((id, task)) = structured(content, metadata, "task", |value| {
            Some((string(value, "id")?.to_owned(), entry(value, "subject")?))
        }) {
            return self.insert(id, task);
        }
        let Some((id, subject)) = result_text(content).find_map(created_task) else {
            return false;
        };
        self.insert(
            id.to_owned(),
            PlanEntry {
                content: subject.chars().take(MAX_TASK_LABEL).collect(),
                priority: Default::default(),
                status: PlanEntryStatus::Pending,
            },
        )
    }

    fn update(&mut self, input: &Value, content: &Value, metadata: &Value) -> bool {
        let Some(id) = string(input, "taskId") else {
            return false;
        };
        if structured(content, metadata, "success", Value::as_bool) != Some(true)
            || structured(content, metadata, "taskId", |value| {
                Some(value.as_str()? == id)
            }) == Some(false)
        {
            return false;
        }
        if input["status"] == "deleted" {
            return self.tasks.remove(id).is_some();
        }
        if let Some(task) = self.tasks.get_mut(id) {
            if let Some(subject) = string(input, "subject") {
                task.content = subject.chars().take(MAX_TASK_LABEL).collect();
            }
            if let Some(status) = status(input) {
                task.status = status;
            }
        } else if let Some(task) = entry(input, "subject") {
            return self.insert(id.to_owned(), task);
        } else {
            return false;
        }
        true
    }

    fn load(&mut self, metadata: &Value) -> bool {
        let Some(tasks) = metadata["tasks"].as_array() else {
            return false;
        };
        self.tasks = tasks
            .iter()
            .take(MAX_TASKS)
            .filter_map(|task| Some((string(task, "id")?.to_owned(), entry(task, "subject")?)))
            .collect();
        true
    }

    fn insert(&mut self, id: String, task: PlanEntry) -> bool {
        if id.is_empty()
            || id.len() > 128
            || self.tasks.len() >= MAX_TASKS && !self.tasks.contains_key(&id)
        {
            return false;
        }
        if self.tasks.get(&id) == Some(&task) {
            return false;
        }
        self.tasks.insert(id, task);
        true
    }
}

fn entry(value: &Value, label: &str) -> Option<PlanEntry> {
    Some(PlanEntry {
        content: string(value, label)?.chars().take(MAX_TASK_LABEL).collect(),
        priority: Default::default(),
        status: status(value).unwrap_or_default(),
    })
}

fn status(value: &Value) -> Option<PlanEntryStatus> {
    match string(value, "status")? {
        "pending" => Some(PlanEntryStatus::Pending),
        "in_progress" => Some(PlanEntryStatus::InProgress),
        "completed" => Some(PlanEntryStatus::Completed),
        _ => None,
    }
}

fn structured<T>(
    content: &Value,
    metadata: &Value,
    key: &str,
    field: impl Fn(&Value) -> Option<T>,
) -> Option<T> {
    field(&metadata[key]).or_else(|| {
        result_text(content).find_map(|text| {
            let decoded = serde_json::from_str::<Value>(text).ok()?;
            field(&decoded[key])
        })
    })
}

fn created_task(text: &str) -> Option<(&str, &str)> {
    let (id, subject) = text
        .strip_prefix("Task #")?
        .split_once(" created successfully: ")?;
    (!id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit())).then_some((id, subject))
}
