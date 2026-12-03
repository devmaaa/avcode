//! The virtual rows and activity for each turn, maintained as entries arrive.

use std::collections::HashMap;

use avcode_events::{PlanEntryStatus, ToolCall, ToolKind, ToolStatus};

use super::{Item, native::NativeTimelines};

#[derive(Debug, Default)]
pub(crate) struct Timeline {
    rows: Vec<usize>,
    row_by_item: Vec<usize>,
    groups: HashMap<usize, Activity>,
    starts: HashMap<usize, u64>,
    prompts: Vec<usize>,
    active: Option<usize>,
    started: Option<u64>,
    chronological: bool,
    partial: bool,
    pub(crate) elapsed: Option<u64>,
}

#[derive(Debug, Default)]
pub(crate) struct Activity {
    pub(crate) items: Vec<usize>,
    pub(crate) important: Vec<usize>,
    pub(crate) label: String,
    pub(crate) current: Option<usize>,
    pub(crate) native_markers: usize,
    pub(crate) failed: usize,
}

impl Timeline {
    pub(crate) fn rows(&self) -> &[usize] {
        &self.rows
    }

    pub(crate) fn row(&self, item: usize) -> Option<usize> {
        self.row_by_item.get(item).copied()
    }

    pub(crate) fn group(&self, item: usize) -> Option<&Activity> {
        self.groups.get(&item)
    }

    pub(crate) fn group_items(&self) -> impl Iterator<Item = usize> + '_ {
        self.groups.keys().copied()
    }

    pub(crate) fn time(&self, item: usize) -> Option<u64> {
        self.starts.get(&item).copied()
    }

    /// The time to draw above prompt `item`: only where the day changed or
    /// more than an hour passed since the turn before (never above the
    /// first), with that previous time.
    pub(crate) fn rule(&self, item: usize) -> Option<(u64, u64)> {
        let at = self.time(item)?;
        let position = self.prompts.binary_search(&item).ok()?;
        let before = self.time(*self.prompts.get(position.checked_sub(1)?)?)?;
        crate::conversation::turn::needs_rule(before, at).then_some((before, at))
    }

    pub(crate) fn prompts(&self) -> &[usize] {
        &self.prompts
    }

    pub(crate) fn started(&self) -> Option<u64> {
        if self.partial { None } else { self.started }
    }

    pub(crate) fn active_group(&self) -> Option<usize> {
        self.active
    }

    pub(crate) fn current(&self) -> Option<usize> {
        self.groups.get(&self.active?)?.current
    }

    pub(super) fn start(&mut self, item: usize, time: u64) {
        self.starts.insert(item, time);
        self.prompts.push(item);
        self.begin(time);
    }

    pub(super) fn start_engine(&mut self, time: u64) {
        self.begin(time);
    }

    pub(super) fn start_native(&mut self, time: u64) {
        self.chronological = true;
        self.begin(time);
    }

    pub(super) fn start_partial(&mut self) {
        self.begin(0);
        self.partial = true;
    }

    fn begin(&mut self, time: u64) {
        self.partial = false;
        self.started = Some(time);
        self.elapsed = None;
        self.active = None;
    }

    pub(super) fn settle(
        &mut self,
        time: u64,
        items: &[Item],
        native: &NativeTimelines,
    ) -> Option<usize> {
        self.elapsed = self.started();
        self.elapsed = self.elapsed.map(|start| time.saturating_sub(start));
        self.started = None;
        self.partial = false;
        let active = self.active.take();
        if self.chronological {
            for group in self.groups.values_mut() {
                group.refresh(items, native, false);
            }
        } else if let Some(group) = active.and_then(|item| self.groups.get_mut(&item)) {
            group.refresh(items, native, false);
        }
        active
    }

    pub(super) fn update(&mut self, item: usize, items: &[Item], native: &NativeTimelines) {
        let work = matches!(
            items[item],
            Item::Thought { .. }
                | Item::Tool(_)
                | Item::Plan(_)
                | Item::Subagent { .. }
                | Item::Delegation(_)
        );
        let new = self.row_by_item.len() == item;
        if new {
            if self.chronological && matches!(items[item], Item::Message { .. }) {
                self.active = None;
            }
            let row = if work && self.started.is_some() {
                let group = *self.active.get_or_insert(item);
                if group == item {
                    self.rows.push(item);
                }
                let activity = self.groups.entry(group).or_default();
                activity.items.push(item);
                if matches!(items[item], Item::Subagent { .. }) {
                    activity.native_markers += 1;
                }
                self.row_by_item
                    .get(group)
                    .copied()
                    .unwrap_or(self.rows.len() - 1)
            } else {
                self.rows.push(item);
                self.rows.len() - 1
            };
            self.row_by_item.push(row);
        }
        if work && (new || matches!(items[item], Item::Tool(_) | Item::Plan(_))) {
            self.refresh_group(item, items, native);
        }
    }

    pub(super) fn refresh_group(&mut self, item: usize, items: &[Item], native: &NativeTimelines) {
        let Some(group) = self.row(item).map(|row| self.rows[row]) else {
            return;
        };
        if let Some(activity) = self.groups.get_mut(&group) {
            let running =
                self.active == Some(group) || (self.chronological && self.started.is_some());
            activity.refresh(items, native, running);
        }
    }
}

impl Activity {
    fn refresh(&mut self, items: &[Item], native: &NativeTimelines, running: bool) {
        let mut counts = Outcomes::default();
        self.important.clear();
        let mut pending = None;
        self.current = None;
        for &index in &self.items {
            match &items[index] {
                Item::Tool(call)
                    if call.kind != ToolKind::Delegate
                        && !native.replaces_tool(index, &items[index]) =>
                {
                    counts.record(call);
                    if matches!(call.status, ToolStatus::Failed | ToolStatus::Background)
                        || (running && !call.status.is_finished())
                    {
                        self.important.push(index);
                    }
                    if running {
                        match call.status {
                            ToolStatus::InProgress => self.current = Some(index),
                            ToolStatus::Pending => pending = Some(index),
                            _ => {}
                        }
                    }
                }
                Item::Plan(_) => self.important.push(index),
                Item::Thought { .. } => counts.thought = true,
                _ => {}
            }
        }
        self.current = self.current.or(pending);
        self.failed = counts.failed;
        self.label = counts.line(running);
    }
}

#[derive(Default)]
struct Outcomes {
    completed: [usize; 8],
    failed: usize,
    unfinished: usize,
    in_progress: usize,
    thought: bool,
    calls: [usize; 8],
}

const WORK: [(&str, &str, &str); 8] = [
    ("Read", "file", "files"),
    ("Edited", "file", "files"),
    ("Ran", "command", "commands"),
    ("Ran", "search", "searches"),
    ("Fetched", "resource", "resources"),
    ("Deleted", "file", "files"),
    ("Moved", "item", "items"),
    ("Used", "other tool", "other tools"),
];

impl Outcomes {
    fn record(&mut self, call: &ToolCall) {
        match call.status {
            ToolStatus::Failed => self.failed += 1,
            ToolStatus::InProgress | ToolStatus::Background => {
                self.unfinished += 1;
                self.in_progress += 1;
            }
            ToolStatus::Completed => {
                let kind = kind_index(call.kind);
                self.completed[kind] += target_count(call);
                self.calls[kind] += 1;
            }
            _ => self.unfinished += 1,
        }
    }

    fn line(&self, running: bool) -> String {
        let completed = self
            .completed
            .iter()
            .zip(WORK)
            .enumerate()
            .filter(|(_, (count, _))| **count > 0);
        let mut parts = Vec::new();
        let mut more = 0;
        for (kind, (&count, (verb, singular, plural))) in completed {
            if parts.len() < 3 {
                let noun = if count == 1 { singular } else { plural };
                parts.push(format!("{verb} {count} {noun}"));
            } else {
                more += self.calls[kind];
            }
        }
        if more > 0 {
            parts.push(format!("{more} more"));
        }
        if self.unfinished > 0 {
            let status = match (running, self.in_progress > 0) {
                (true, true) => "in progress",
                (true, false) => "waiting to start",
                (false, _) => "unfinished",
            };
            parts.push(format!("{} {status}", self.unfinished));
        }
        if parts.is_empty() {
            parts.push(
                if self.thought && self.failed == 0 {
                    "Reasoning"
                } else {
                    "Turn activity"
                }
                .into(),
            );
        }
        parts.join(" · ")
    }
}

fn target_count(call: &ToolCall) -> usize {
    if !matches!(
        call.kind,
        ToolKind::Read | ToolKind::Edit | ToolKind::Delete
    ) {
        return 1;
    }
    call.locations
        .iter()
        .map(|location| location.path.as_str())
        .chain(call.content.iter().filter_map(|content| match content {
            avcode_events::ToolCallContent::Diff(diff) => Some(diff.path.as_str()),
            avcode_events::ToolCallContent::BinaryDiff { path, .. } => Some(path.as_str()),
            _ => None,
        }))
        .collect::<std::collections::HashSet<_>>()
        .len()
        .max(1)
}

fn kind_index(kind: ToolKind) -> usize {
    match kind {
        ToolKind::Read => 0,
        ToolKind::Edit => 1,
        ToolKind::Execute => 2,
        ToolKind::Search => 3,
        ToolKind::Fetch => 4,
        ToolKind::Delete => 5,
        ToolKind::Move => 6,
        _ => 7,
    }
}

pub(crate) fn plan_step(items: &[avcode_events::PlanEntry]) -> Option<&str> {
    items
        .iter()
        .find(|step| step.status == PlanEntryStatus::InProgress)
        .map(|step| step.content.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use avcode_events::{Location, ToolCallId};

    #[test]
    fn outcomes_name_completed_work_and_keep_failed_calls_reachable() {
        let mut read = ToolCall::new(ToolCallId("read".into()), "Inspect logs", ToolKind::Read);
        read.status = ToolStatus::Completed;
        read.locations = ["log", "log", "report"]
            .map(|path| Location {
                path: path.into(),
                line: None,
            })
            .into();
        let mut edit = ToolCall::new(ToolCallId("edit".into()), "Change report", ToolKind::Edit);
        edit.status = ToolStatus::Failed;
        let items = [
            Item::User {
                text: "Check the log".into(),
            },
            Item::Tool(read),
            Item::Message {
                text: "I found it".into(),
            },
            Item::Tool(edit),
            Item::Plan(Vec::new()),
        ];
        let mut timeline = Timeline::default();
        timeline.start(0, 10);
        let native = NativeTimelines::default();
        for index in 0..items.len() {
            timeline.update(index, &items, &native);
        }
        assert_eq!(timeline.settle(100, &items, &native), Some(1));
        assert_eq!(timeline.rows(), [0, 1, 2]);
        assert_eq!(timeline.row(3), Some(1));
        let activity = timeline.group(1).expect("activity");
        assert_eq!(activity.label, "Read 2 files");
        assert_eq!(activity.failed, 1);
        assert_eq!(activity.important, [3, 4]);
        assert_eq!(timeline.elapsed, Some(90));
    }
    #[test]
    fn a_new_stream_only_updates_its_virtual_row() {
        let mut timeline = Timeline::default();
        let mut items = Vec::new();
        let native = NativeTimelines::default();
        for turn in 0..500 {
            let start = items.len();
            timeline.start(start, turn);
            items.push(Item::User {
                text: "Review the notes".into(),
            });
            timeline.update(start, &items, &native);
            items.push(Item::Thought {
                text: "Check the file".into(),
            });
            timeline.update(start + 1, &items, &native);
            timeline.settle(turn + 1, &items, &native);
        }
        let first = timeline
            .group(1)
            .expect("first turn activity")
            .label
            .as_ptr();
        let last = items.len();
        timeline.start(last, 1_000);
        items.push(Item::User {
            text: "Continue".into(),
        });
        timeline.update(last, &items, &native);
        items.push(Item::Message {
            text: "First chunk".into(),
        });
        for _ in 0..2_100 {
            timeline.update(last + 1, &items, &native);
        }
        assert_eq!(timeline.rows().len(), 1_002);
        assert_eq!(
            timeline
                .group(1)
                .expect("first turn activity")
                .label
                .as_ptr(),
            first
        );
    }
}
