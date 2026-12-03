//! Native activity shares the ACP connection but has its own session identity.

use std::collections::HashMap;

use avcode_events::{
    NativeSubagentItem, NativeTimelineGapReason, SubagentStatus, ThreadEvent, ToolStatus,
};
use serde_json::Value;

use super::{Shape, Translator, Update};

const MAX_CHILDREN: usize = 128;

#[derive(Debug, Default)]
pub(in crate::acp) struct Subagents {
    children: HashMap<String, Child>,
}

#[derive(Debug)]
struct Child {
    translator: Translator,
    parent: Option<String>,
    title: Option<String>,
    status: SubagentStatus,
}

#[derive(Default)]
pub(in crate::acp) struct Activity {
    pub events: Vec<ThreadEvent>,
    pub drift: bool,
    pub cancelled: Option<String>,
}

impl Subagents {
    pub(in crate::acp) fn settle_tool_output(
        &mut self,
        status: Option<ToolStatus>,
    ) -> Vec<ThreadEvent> {
        self.children
            .iter_mut()
            .flat_map(|(id, child)| {
                child
                    .translator
                    .settle_tool_output(status)
                    .into_iter()
                    .filter_map(|event| native_tool_event(id, event))
            })
            .collect()
    }

    pub(in crate::acp) fn running(&self) -> Vec<String> {
        self.children
            .iter()
            .filter(|(_, child)| {
                matches!(
                    child.status,
                    SubagentStatus::Started
                        | SubagentStatus::Running
                        | SubagentStatus::RequiresAction
                )
            })
            .map(|(id, _)| id.clone())
            .collect()
    }

    pub(in crate::acp) fn incomplete(&self, reason: NativeTimelineGapReason) -> Vec<ThreadEvent> {
        self.children
            .iter()
            .filter(|(_, child)| {
                matches!(
                    child.status,
                    SubagentStatus::Started
                        | SubagentStatus::Running
                        | SubagentStatus::RequiresAction
                )
            })
            .map(|(id, _)| ThreadEvent::NativeTimelineGap {
                id: id.clone(),
                reason,
            })
            .collect()
    }

    pub(in crate::acp) fn contains(&self, id: &str) -> bool {
        self.children.contains_key(id)
    }

    pub(in crate::acp) fn update(&mut self, root: &str, params: &Value) -> Activity {
        let mut out = Activity::default();
        let mut shape = Shape::default();
        shape.fields(params, &["sessionId", "update"]);
        let update = &params["update"];
        match session_id(params) {
            Some(parent) if update["sessionUpdate"] == "subagent_update" => {
                self.announce(&mut shape, root, parent, update, &mut out);
            }
            Some(id) if self.contains(id) => {
                self.child_update(id, update, &mut out);
            }
            _ => shape.drift = true,
        }
        out.drift |= shape.drift;
        out
    }

    fn announce(
        &mut self,
        shape: &mut Shape,
        root: &str,
        parent: &str,
        update: &Value,
        out: &mut Activity,
    ) {
        shape.fields(
            update,
            &[
                "sessionUpdate",
                "sessionId",
                "title",
                "description",
                "state",
                "capabilities",
                "cwd",
                "additionalDirectories",
                "_meta",
            ],
        );
        let Some(id) = shape.parsed(session_id(update)) else {
            return;
        };
        if id == root
            || (parent != root && !self.contains(parent))
            || !self.valid_parent(id, parent)
        {
            shape.drift = true;
            return;
        }
        if !self.children.contains_key(id) && self.children.len() >= MAX_CHILDREN {
            out.events.push(ThreadEvent::NativeTimelineGap {
                id: id.to_owned(),
                reason: NativeTimelineGapReason::OutputLimit,
            });
            return;
        }
        let agent = self
            .children
            .entry(id.to_owned())
            .or_insert_with(Child::new);
        let first = agent.parent.is_none();
        agent.parent = Some(parent.to_owned());
        if agent.patch(shape, update) || first {
            out.events.push(agent.event(root, id));
        }
        if update["state"]["state"] == "idle" {
            let status = if agent.status == SubagentStatus::Cancelled {
                ToolStatus::Stopped
            } else {
                ToolStatus::Unresolved
            };
            out.events.extend(
                agent
                    .translator
                    .settle_tool_output(Some(status))
                    .into_iter()
                    .filter_map(|event| native_tool_event(id, event)),
            );
        }
        if update["state"]["state"] == "idle" && update["state"]["stopReason"] == "cancelled" {
            out.cancelled = Some(id.to_owned());
        }
    }

    fn valid_parent(&self, child: &str, parent: &str) -> bool {
        if self
            .children
            .get(child)
            .and_then(|agent| agent.parent.as_deref())
            .is_some_and(|old| old != parent)
        {
            return false;
        }
        let mut ancestor = Some(parent);
        while let Some(id) = ancestor {
            if id == child {
                return false;
            }
            ancestor = self
                .children
                .get(id)
                .and_then(|agent| agent.parent.as_deref());
        }
        true
    }

    fn child_update(&mut self, id: &str, update: &Value, out: &mut Activity) {
        let Some(child) = self.children.get_mut(id) else {
            return;
        };
        let (activity, drift) = child.translator.translate(update);
        out.drift |= drift;
        let events = match activity {
            Some(Update::Event(event)) => [Some(event), None],
            Some(Update::Addressed { item, chunk }) => [Some(item), Some(chunk)],
            _ => return,
        };
        for item in events
            .into_iter()
            .flatten()
            .filter_map(NativeSubagentItem::from_event)
        {
            out.events.push(ThreadEvent::NativeSubagentEntry {
                owning_turn_start: None,
                id: id.to_owned(),
                item,
            });
        }
    }

    pub(in crate::acp) fn permission_translator(&mut self, id: &str) -> Option<&mut Translator> {
        Some(&mut self.children.get_mut(id)?.translator)
    }

    pub(in crate::acp) fn remember_history(&mut self, root: &str, params: &Value) {
        let (Some(parent), Some(id)) = (session_id(params), session_id(&params["update"])) else {
            return;
        };
        if self.children.len() < MAX_CHILDREN
            && id != root
            && (parent == root || self.contains(parent))
            && self.valid_parent(id, parent)
        {
            self.children.entry(id.to_owned()).or_insert_with(|| Child {
                parent: Some(parent.to_owned()),
                ..Child::new()
            });
        }
    }
}

fn native_tool_event(id: &str, event: ThreadEvent) -> Option<ThreadEvent> {
    Some(ThreadEvent::NativeSubagentEntry {
        id: id.to_owned(),
        item: NativeSubagentItem::from_event(event)?,
        owning_turn_start: None,
    })
}

impl Child {
    fn new() -> Self {
        Self {
            translator: Translator::default(),
            parent: None,
            title: None,
            status: SubagentStatus::Unknown,
        }
    }

    fn patch(&mut self, shape: &mut Shape, update: &Value) -> bool {
        let mut changed = false;
        if let Some(title) = update.get("title")
            && (title.is_null() || title.is_string())
            && self.title.as_deref() != title.as_str()
        {
            self.title = title.as_str().map(str::to_owned);
            changed = true;
        }
        shape.drift |= !update["title"].is_null() && !update["title"].is_string();
        if let Some(state) = update.get("state")
            && let Some(status) = status(shape, state)
            && self.status != status
        {
            self.status = status;
            changed = true;
        }
        changed
    }

    fn event(&self, root: &str, id: &str) -> ThreadEvent {
        ThreadEvent::Subagent {
            id: id.to_owned(),
            status: self.status,
            title: self.title.clone(),
            parent: self
                .parent
                .as_ref()
                .filter(|id| id.as_str() != root)
                .cloned(),
            tool_call: None,
        }
    }
}

pub(in crate::acp) fn session_id(value: &Value) -> Option<&str> {
    value["sessionId"]
        .as_str()
        .filter(|id| !id.trim().is_empty())
}

fn status(shape: &mut Shape, state: &Value) -> Option<SubagentStatus> {
    if state.is_null() {
        return Some(SubagentStatus::Unknown);
    }
    shape.fields(state, &["state", "stopReason", "error", "_meta"]);
    Some(match shape.parsed(state["state"].as_str())? {
        "running" => SubagentStatus::Running,
        "requires_action" => SubagentStatus::RequiresAction,
        "unknown" => SubagentStatus::Unknown,
        "idle" => match state["stopReason"].as_str() {
            Some("end_turn") => SubagentStatus::Completed,
            Some("cancelled") => SubagentStatus::Cancelled,
            Some("error") => SubagentStatus::Failed,
            _ => SubagentStatus::Idle,
        },
        _ => {
            shape.drift = true;
            SubagentStatus::Unknown
        }
    })
}
