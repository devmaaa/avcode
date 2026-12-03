//! Translates one ACP session update without reading or writing a process.

mod checklist;
mod command;
mod compaction;
pub(super) mod native;
mod permission_contract;
mod tools;

use std::collections::{HashMap, HashSet};

use avcode_events::{
    PlanEntry, PlanEntryPriority, PlanEntryStatus, ThreadEvent, ToolCallId, Usage,
};
use serde_json::Value;

use self::tools::ToolState;
use super::protocol;

#[derive(Debug, Default)]
pub(super) struct Translator {
    working_folder: Option<String>,
    tools: HashMap<ToolCallId, ToolState>,
    checklists: HashSet<String>,
    compactions: compaction::Compactions,
    last_message: Option<String>,
    last_thought: Option<String>,
}

// The event is moved directly to the turn, avoiding a heap allocation for each chunk.
#[allow(clippy::large_enum_variant)]
pub(super) enum Update {
    Event(ThreadEvent),
    Addressed {
        item: ThreadEvent,
        chunk: ThreadEvent,
    },
    Mode(String),
    Configuration,
}

#[derive(Default)]
pub(super) struct Shape {
    pub(super) drift: bool,
}

impl Shape {
    fn fields(&mut self, value: &Value, fields: &[&str]) {
        self.drift |= protocol::has_extra(value, fields);
    }

    fn parsed<T>(&mut self, result: Option<T>) -> Option<T> {
        self.drift |= result.is_none();
        result
    }

    fn optional_text(&mut self, value: &Value) -> Option<String> {
        if value.is_null() {
            return None;
        }
        self.parsed(value.as_str()).map(str::to_owned)
    }

    fn list<T>(
        &mut self,
        value: &Value,
        mut parse: impl FnMut(&mut Self, &Value) -> Option<T>,
    ) -> Option<Vec<T>> {
        if value.is_null() {
            return None;
        }
        let entries = self.parsed(value.as_array())?;
        let items = entries
            .iter()
            .filter_map(|entry| {
                let parsed = parse(self, entry);
                self.parsed(parsed)
            })
            .collect();
        Some(items)
    }
}

impl Translator {
    pub(super) fn with_working_folder(mut self, folder: &str) -> Self {
        if std::path::Path::new(folder).is_absolute() && !folder.contains('\0') {
            self.working_folder = Some(folder.into());
        }
        self
    }

    pub(super) fn begin_prompt(&mut self) {
        self.checklists.clear();
        self.last_message = None;
        self.last_thought = None;
    }

    pub(super) fn translate(&mut self, value: &Value) -> (Option<Update>, bool) {
        let mut shape = Shape::default();
        let update = self.update(&mut shape, value);
        (update, shape.drift)
    }

    fn update(&mut self, shape: &mut Shape, value: &Value) -> Option<Update> {
        let event = match value["sessionUpdate"].as_str() {
            Some("agent_message_chunk" | "agent_thought_chunk") => {
                shape.fields(value, &["sessionUpdate", "content", "messageId"]);
                let text = block_text(shape, &value["content"])?;
                let answer = value["sessionUpdate"] == "agent_message_chunk";
                let chunk = if answer {
                    ThreadEvent::MessageChunk { text }
                } else {
                    ThreadEvent::ThoughtChunk { text }
                };
                let id = if value["messageId"].is_null() {
                    None
                } else {
                    shape.parsed(
                        value["messageId"]
                            .as_str()
                            .filter(|id| crate::thread_log::bounded_harness_id(id)),
                    )
                };
                let last = if answer {
                    &mut self.last_message
                } else {
                    &mut self.last_thought
                };
                if id != last.as_deref() {
                    *last = id.map(str::to_owned);
                    if let Some(id) = id {
                        let item = if answer {
                            ThreadEvent::MessageItem { id: id.into() }
                        } else {
                            ThreadEvent::ThoughtItem { id: id.into() }
                        };
                        return Some(Update::Addressed { item, chunk });
                    }
                }
                chunk
            }
            Some("tool_call" | "tool_call_update") => {
                if let Some(plan) = self.checklist(shape, value) {
                    plan?
                } else {
                    return self.tool_update(shape, value);
                }
            }
            Some("plan") => {
                shape.fields(value, &["sessionUpdate", "entries"]);
                ThreadEvent::Plan {
                    entries: shape.list(&value["entries"], plan_entry)?,
                }
            }
            Some("compaction_update" | "compaction_summary_chunk") => {
                self.compactions.update(shape, value)?
            }
            Some("usage_update") => {
                shape.fields(
                    value,
                    &[
                        "sessionUpdate",
                        "used",
                        "size",
                        "cost",
                        "inputTokens",
                        "outputTokens",
                        "totalTokens",
                    ],
                );
                ThreadEvent::Usage(Usage {
                    input_tokens: value["inputTokens"].as_u64(),
                    output_tokens: value["outputTokens"].as_u64(),
                    total_tokens: value["totalTokens"].as_u64(),
                    context_used: value["used"].as_u64(),
                    context_size: value["size"].as_u64(),
                })
            }
            Some("current_mode_update") => {
                shape.fields(value, &["sessionUpdate", "currentModeId"]);
                let mode = shape.parsed(value["currentModeId"].as_str())?;
                return Some(Update::Mode(mode.to_owned()));
            }
            Some("config_option_update") => {
                shape.fields(value, &["sessionUpdate", "configOptions"]);
                return Some(Update::Configuration);
            }
            Some(
                "user_message_chunk"
                | "available_commands_update"
                | "session_info_update"
                | "notice"
                | "plan_update"
                | "plan_removed"
                | "subagent_update"
                | "session_message"
                | "session_message_chunk",
            ) => return None,
            _ => {
                shape.drift = true;
                return None;
            }
        };
        Some(Update::Event(event))
    }
}

fn block_text(shape: &mut Shape, content: &Value) -> Option<String> {
    match content["type"].as_str() {
        Some("text") => {
            shape.fields(content, &["type", "text", "annotations"]);
            shape.parsed(content["text"].as_str()).map(str::to_owned)
        }
        Some("image" | "audio" | "resource_link" | "resource") => None,
        _ => {
            shape.drift = true;
            None
        }
    }
}

fn plan_entry(shape: &mut Shape, entry: &Value) -> Option<PlanEntry> {
    shape.fields(entry, &["content", "priority", "status"]);
    Some(PlanEntry {
        content: entry["content"].as_str()?.to_owned(),
        priority: match entry["priority"].as_str() {
            Some("high") => PlanEntryPriority::High,
            Some("medium") => PlanEntryPriority::Medium,
            Some("low") => PlanEntryPriority::Low,
            _ => {
                shape.drift = true;
                PlanEntryPriority::Unknown
            }
        },
        status: match entry["status"].as_str() {
            Some("pending") => PlanEntryStatus::Pending,
            Some("in_progress") => PlanEntryStatus::InProgress,
            Some("completed") => PlanEntryStatus::Completed,
            _ => {
                shape.drift = true;
                PlanEntryStatus::Unknown
            }
        },
    })
}

#[cfg(test)]
mod tests;
