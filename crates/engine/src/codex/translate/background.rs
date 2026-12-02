//! Bounded ownership of commands that can outlive their Codex turn.

use std::collections::HashMap;

use avcode_events::{ThreadEvent, ToolCallId, ToolCallUpdate, ToolStatus};
use serde_json::Value;

use super::{Activity, Translation, field, identity, tool_id};

const MAX_BACKGROUND_COMMANDS: usize = 8;

#[derive(Default)]
pub(super) struct Background(HashMap<ToolCallId, Option<String>>);

impl Background {
    pub(super) fn matches_process(&self, id: &ToolCallId, item: &Value) -> bool {
        self.0
            .get(id)
            .and_then(Option::as_deref)
            .is_none_or(|expected| {
                item["processId"].is_null() || identity(item, "processId") == Some(expected)
            })
    }

    pub(super) fn track(&mut self, id: ToolCallId, item: &Value, finished: bool) {
        if finished && item["status"] != "inProgress" {
            self.0.remove(&id);
        } else if item["status"] == "inProgress"
            && (self.0.len() < MAX_BACKGROUND_COMMANDS || self.0.contains_key(&id))
        {
            let process = identity(item, "processId").map(str::to_owned);
            if process.is_some()
                || matches!(
                    field(item, "source"),
                    "unifiedExecStartup" | "unifiedExecInteraction"
                )
            {
                let saved = self.0.entry(id).or_default();
                if saved.is_none() {
                    *saved = process;
                }
            }
        }
    }

    pub(super) fn ids(&self) -> Vec<ToolCallId> {
        let mut ids: Vec<_> = self.0.keys().cloned().collect();
        ids.sort_by(|a, b| a.0.cmp(&b.0));
        ids
    }

    pub(super) fn settle(&self, tools: &super::Tools) -> Vec<ThreadEvent> {
        self.ids()
            .into_iter()
            .map(|id| {
                let content = tools.retained_command(&id);
                let mut update = ToolCallUpdate::new(id).status(ToolStatus::Unresolved);
                update.content = content;
                ThreadEvent::ToolCallUpdate(update)
            })
            .collect()
    }
}

impl Activity {
    pub(super) fn late_command(&mut self, method: &str, params: &Value) -> Option<Translation> {
        let item = &params["item"];
        let id = match method {
            "item/commandExecution/outputDelta" => identity(params, "itemId"),
            "item/completed" if item["type"] == "commandExecution" => identity(item, "id"),
            _ => None,
        }?;
        let id = tool_id(&self.thread, &self.turn, id);
        self.background.0.get(&id)?;
        if !self.background.matches_process(&id, item) {
            return Some(Translation::notice(
                "ignored a completion for a different command process",
            ));
        }
        if method == "item/completed" {
            self.background.track(id.clone(), item, true);
            return Some(self.tools.item(id, item, true));
        }
        let mut out = self.tools.output(&id, field(params, "delta"));
        for event in &mut out.events {
            if let ThreadEvent::ToolCallUpdate(update) = event {
                update.status = None;
            }
        }
        Some(out)
    }

    pub(super) fn retire(self) -> Self {
        let mut activity = Self::new(self.thread, self.turn);
        activity.tools = self.tools.keep_commands(&self.background.ids());
        activity.background = self.background;
        activity
    }
}
