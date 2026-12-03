//! Remembers the owning turn even when a native subagent outlives it.

use std::collections::{HashMap, HashSet};

#[cfg(test)]
use avcode_events::ThreadLogEntry;
use avcode_events::{NativeTimelineGapReason, Seq, ThreadEvent};
use avcode_storage::NativeOwner;

use crate::thread_log::LogError;
use crate::thread_store::ThreadStore;

#[derive(Default)]
pub(crate) struct Ownership {
    pub(super) turn: Option<Seq>,
    pub(super) scope: Option<Seq>,
    starts: HashMap<String, Seq>,
    gaps: HashSet<String>,
}

impl Ownership {
    #[cfg(test)]
    pub(crate) fn from_log(entries: &[ThreadLogEntry]) -> Self {
        let mut scope = Self::default();
        for entry in entries {
            match &entry.event {
                event if event.opens_turn() => scope.turn = Some(entry.seq),
                ThreadEvent::TurnEnd { .. } => scope.turn = None,
                ThreadEvent::HarnessSessionReset => scope.reset(entry.seq),
                event => scope.remember(event),
            }
        }
        scope
    }

    #[cfg(test)]
    pub(crate) fn owner(&self, id: &str) -> NativeOwner {
        NativeOwner {
            turn: self.starts.get(id).copied(),
            gap: self.gaps.contains(id),
        }
    }

    pub(super) async fn load(
        &mut self,
        store: &ThreadStore,
        thread: &avcode_events::ThreadId,
        events: &[ThreadEvent],
    ) -> Result<(), LogError> {
        let mut ids = HashSet::new();
        for event in events {
            match event {
                ThreadEvent::Subagent {
                    parent: Some(parent),
                    ..
                } => {
                    ids.insert(parent.clone());
                }
                ThreadEvent::NativeSubagentEntry { id, .. }
                | ThreadEvent::NativeTimelineGap { id, .. } => {
                    ids.insert(id.clone());
                }
                ThreadEvent::HarnessSessionReset => break,
                _ => {}
            }
        }
        self.starts.clear();
        self.gaps.clear();
        if !ids.is_empty() {
            for (id, NativeOwner { turn, gap }) in store
                .native_owners(thread, self.scope, ids.into_iter().collect())
                .await?
            {
                self.associate(&id, turn);
                if gap {
                    self.gaps.insert(id);
                }
            }
        }
        Ok(())
    }

    pub(super) fn reset(&mut self, seq: Seq) {
        self.starts.clear();
        self.gaps.clear();
        self.scope = Some(seq);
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
            _ => {}
        }
    }

    fn associate(&mut self, id: &str, start: Option<Seq>) {
        if let Some(start) = start {
            self.starts.entry(id.to_owned()).or_insert(start);
        }
    }
}
