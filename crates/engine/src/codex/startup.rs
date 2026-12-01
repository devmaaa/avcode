//! Tracks MCP server startup failures without retaining their diagnostics.

use std::collections::{HashSet, VecDeque};

use serde_json::{Value, json};

use super::protocol::{Message, identity};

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
        if self.0.len() == BACKLOG {
            self.0.pop_front();
        }
        self.0.push_back(Message::Notification {
            method: METHOD.into(),
            params: json!({"threadId":thread,"name":name,"status":status}),
        });
    }

    pub(super) fn drain(&mut self) -> impl Iterator<Item = Message> + '_ {
        self.0.drain(..)
    }
}

fn name(params: &Value) -> Option<&str> {
    identity(params, "name").filter(|name| name.len() <= 256)
}
