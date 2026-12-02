//! Records command text as edits and retains a bounded fallback at settlement.

use avcode_events::{
    ThreadEvent, ToolCallContent, ToolCallId, ToolCallUpdate, ToolKind, ToolOutputRetention,
};
use serde_json::Value;

use crate::driver::tool_output::ProgressBudget;

use super::super::terminal::Terminal;
use super::{Tools, Translation, presentation};

#[derive(Default)]
pub(super) struct CommandOutput {
    terminal: Terminal,
    progress: ProgressBudget,
    actions: Vec<ToolCallContent>,
    preview_offset: usize,
}

impl Tools {
    pub(in crate::codex) fn output(&mut self, id: &ToolCallId, delta: &str) -> Translation {
        if delta.is_empty() || self.settled.contains(id) || self.denied.contains_key(id) {
            return Translation::default();
        }
        let mut result = Translation {
            tool_progress: true,
            ..Translation::default()
        };
        self.ensure(id, "Run command", ToolKind::Execute, &mut result);
        let output = self.commands.entry(id.clone()).or_default();
        let (retain, new) = output.terminal.push(delta);
        if !output.progress.capped() && (!new.is_empty() || retain < output.preview_offset) {
            output.progress.terminal(
                id,
                retain.saturating_sub(output.preview_offset),
                &new,
                &mut result.events,
            );
        }
        if let Some(content) = output.retained()
            && !new.is_empty()
        {
            let mut update = ToolCallUpdate::new(id.clone());
            update.retention = Some(ToolOutputRetention::Terminal(content));
            result.events.push(ThreadEvent::ToolCallUpdate(update));
        }
        result
    }

    pub(super) fn command(
        &mut self,
        id: &ToolCallId,
        item: &Value,
        finished: bool,
    ) -> Vec<ToolCallContent> {
        let previous = self.commands.remove(id);
        let announced_output = previous.is_some();
        let mut output = previous.unwrap_or_default();
        if item["commandActions"].is_array() {
            output.actions = presentation::command_actions(&item["commandActions"]);
        }
        let aggregate = item["aggregatedOutput"]
            .as_str()
            .filter(|text| !text.is_empty());
        if finished {
            let exit = item["exitCode"].as_i64();
            return output.finish(exit, aggregate);
        }
        if announced_output && aggregate.is_none() {
            self.commands.insert(id.clone(), output);
            return Vec::new();
        }
        if let Some(aggregate) = aggregate {
            let _ = output.terminal.push(aggregate);
            output.preview_offset = output.terminal.omitted_bytes();
        }
        let content = output.content(None);
        self.commands.insert(id.clone(), output);
        content
    }
}

impl CommandOutput {
    pub(in crate::codex::translate) fn retained(&self) -> Option<Vec<ToolCallContent>> {
        self.progress.capped().then(|| self.content(None))
    }

    fn finish(&self, exit: Option<i64>, aggregate: Option<&str>) -> Vec<ToolCallContent> {
        let mut content = aggregate.map_or_else(
            || self.content(exit),
            |text| {
                let mut content = self.actions.clone();
                content.push(ToolCallContent::Terminal {
                    exit_code: exit,
                    output: Terminal::complete(text),
                });
                content
            },
        );
        if let Some(code) = exit {
            content.push(ToolCallContent::Text {
                text: format!("Exit status {code}"),
            });
        }
        content
    }

    fn content(&self, exit_code: Option<i64>) -> Vec<ToolCallContent> {
        let mut content = self.actions.clone();
        let head = if self.progress.capped() {
            self.terminal.head()
        } else {
            ""
        };
        let omitted = self.terminal.omitted_bytes() - head.len();
        if !head.is_empty() {
            content.push(ToolCallContent::Terminal {
                output: head.into(),
                exit_code: None,
            });
        }
        if omitted > 0 {
            content.push(ToolCallContent::TerminalOmitted {
                omitted_bytes: omitted as u64,
            });
        }
        let output = self.terminal.text();
        if !output.is_empty() || exit_code.is_some() {
            content.push(ToolCallContent::Terminal {
                exit_code,
                output: output.into(),
            });
        }
        content
    }
}
