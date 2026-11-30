//! Remembers the owning turn even when a native subagent outlives it.

use std::collections::{HashMap, HashSet};

use avcode_events::{NativeTimelineGapReason, Seq, ThreadEvent, ThreadLogEntry};

#[derive(Default)]
pub(super) struct Ownership {
    pub(super) turn: Option<Seq>,
    starts: HashMap<String, Seq>,
    gaps: HashSet<String>,
}

impl Ownership {
    pub(super) fn from_log(entries: &[ThreadLogEntry]) -> Self {
        let mut scope = Self::default();
        for entry in entries {
            match &entry.event {
                event if event.opens_turn() => scope.turn = Some(entry.seq),
                ThreadEvent::TurnEnd { .. } => scope.turn = None,
                event => scope.remember(event),
            }
        }
        scope
    }

    pub(super) fn attribute(
        &mut self,
        mut event: ThreadEvent,
    ) -> impl Iterator<Item = ThreadEvent> + use<> {
        let mut extra = None;
        let mut keep = true;
        match &mut event {
            ThreadEvent::NativeSubagentEntry {
                id,
                owning_turn_start,
                ..
            } => {
                *owning_turn_start = owning_turn_start
                    .or_else(|| self.starts.get(id).copied())
                    .or(self.turn);
                if owning_turn_start.is_none() && self.gaps.insert(id.clone()) {
                    extra = Some(ThreadEvent::NativeTimelineGap {
                        id: id.clone(),
                        reason: NativeTimelineGapReason::MissingTurnStart,
                    });
                }
            }
            ThreadEvent::NativeTimelineGap { id, .. } => keep = !self.gaps.contains(id),
            _ => {}
        }
        self.remember(&event);
        keep.then_some(event).into_iter().chain(extra)
    }

    fn remember(&mut self, event: &ThreadEvent) {
        match event {
            ThreadEvent::Subagent { id, parent, .. } => {
                let start = parent
                    .as_ref()
                    .and_then(|parent| self.starts.get(parent).copied())
                    .or(self.turn);
                self.associate(id, start);
            }
            ThreadEvent::NativeSubagentEntry {
                id,
                owning_turn_start,
                ..
            } => {
                self.associate(id, owning_turn_start.or(self.turn));
            }
            ThreadEvent::NativeTimelineGap { id, .. } => {
                self.gaps.insert(id.clone());
            }
            ThreadEvent::HarnessSessionReset => {
                self.starts.clear();
                self.gaps.clear();
            }
            _ => {}
        }
    }

    fn associate(&mut self, id: &str, start: Option<Seq>) {
        if let Some(start) = start {
            self.starts.entry(id.to_owned()).or_insert(start);
        }
    }
}
