//! Tracks MCP server startup failures without retaining their diagnostics.

use std::collections::{HashSet, VecDeque};

use serde_json::{Value, json};

use super::protocol::{Message, identity};

pub(super) const HOOK_COMPLETED: &str = "hook/completed";
pub(super) const METHOD: &str = "mcpServer/startupStatus/updated";
const BACKLOG: usize = 8;
const FAILURES: usize = 64;

#[derive(Default)]
pub(super) struct Startup {
    failed: HashSet<String>,
    pub(super) pending: Backlog,
}

#[derive(Default)]
pub(super) struct Backlog(VecDeque<Message>);

impl Startup {
    pub(super) fn should_show(&mut self, thread: &str, params: &Value) -> bool {
        let Some(name) = name(params) else {
            return false;
        };
        if identity(params, "threadId") != Some(thread) {
            return false;
        }
        match params["status"].as_str() {
            Some("failed") if self.failed.len() < FAILURES => self.failed.insert(name.to_owned()),
            Some("ready") => {
                self.failed.remove(name);
                false
            }
            _ => false,
        }
    }
}

impl Backlog {
    pub(super) fn push(&mut self, params: &Value) {
        let (Some(thread), Some(name), Some(status @ ("ready" | "failed"))) = (
            identity(params, "threadId").filter(|id| id.len() <= 128),
            name(params),
            params["status"].as_str(),
        ) else {
            return;
        };
        self.push_message(Message::Notification {
            method: METHOD.into(),
            params: json!({"threadId":thread,"name":name,"status":status}),
        });
    }

    pub(super) fn push_hook(&mut self, params: &Value) {
        let run = &params["run"];
        let (Some(thread), Some(id), Some(status @ ("blocked" | "stopped"))) = (
            identity(params, "threadId"),
            identity(run, "id"),
            run["status"].as_str(),
        ) else {
            return;
        };
        if params["turnId"].is_null() && run["eventName"] == "sessionStart" {
            self.push_message(Message::Notification {
                method: HOOK_COMPLETED.into(),
                params: json!({"threadId":thread,"turnId":null,
                    "run":{"id":id,"eventName":"sessionStart","status":status}}),
            });
        }
    }

    fn push_message(&mut self, message: Message) {
        if self.0.len() == BACKLOG {
            self.0.pop_front();
        }
        self.0.push_back(message);
    }

    pub(super) fn drain(&mut self) -> impl Iterator<Item = Message> + '_ {
        self.0.drain(..)
    }
}

fn name(params: &Value) -> Option<&str> {
    identity(params, "name").filter(|name| name.len() <= 256)
}
