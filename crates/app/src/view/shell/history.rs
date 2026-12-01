//! The trail of threads opened in this window.

use std::collections::VecDeque;

use avcode_events::ThreadId;

#[derive(Clone, Copy)]
pub(in crate::view) enum Direction {
    Back,
    Forward,
}

#[derive(Default)]
pub(in crate::view) struct History {
    trail: Vec<ThreadId>,
    position: usize,
    recent: VecDeque<ThreadId>,
}

impl History {
    pub(in crate::view) fn visit(&mut self, id: &ThreadId) {
        self.remember(id);
        if self.trail.get(self.position) == Some(id) {
            return;
        }
        self.trail.truncate(self.position + 1);
        self.trail.push(id.clone());
        self.position = self.trail.len() - 1;
    }

    pub(in crate::view) fn step(&mut self, direction: Direction) -> Option<ThreadId> {
        let next = match direction {
            Direction::Back => self.position.checked_sub(1)?,
            Direction::Forward => self.position + 1,
        };
        let target = self.trail.get(next)?.clone();
        self.position = next;
        self.remember(&target);
        Some(target)
    }

    pub(in crate::view) fn available(&self) -> (bool, bool) {
        (self.position > 0, self.position + 1 < self.trail.len())
    }

    pub(in crate::view) fn remove(&mut self, id: &ThreadId) {
        let kept_before = self
            .trail
            .iter()
            .take(self.position)
            .filter(|entry| *entry != id)
            .count();
        self.trail.retain(|entry| entry != id);
        self.recent.retain(|entry| entry != id);
        self.position = kept_before.min(self.trail.len().saturating_sub(1));
    }

    pub(in crate::view) fn recent(&self) -> impl Iterator<Item = &ThreadId> {
        self.recent.iter()
    }

    fn remember(&mut self, id: &ThreadId) {
        if self.recent.front() != Some(id) {
            self.recent.retain(|entry| entry != id);
            self.recent.push_front(id.clone());
            self.recent.truncate(40);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_branches_and_removes_unavailable_entries() {
        let [a, b, c, d] = ["a", "b", "c", "d"].map(ThreadId::new);
        let mut history = History::default();
        assert_eq!(history.available(), (false, false));
        for id in [&a, &b, &c] {
            history.visit(id);
        }
        assert_eq!(history.step(Direction::Back), Some(b.clone()));
        assert_eq!(history.available(), (true, true));
        assert_eq!(history.step(Direction::Forward), Some(c.clone()));
        assert_eq!(history.step(Direction::Back), Some(b.clone()));
        history.visit(&d);
        assert_eq!(history.step(Direction::Forward), None);
        history.remove(&b);
        assert_eq!(history.recent().collect::<Vec<_>>(), [&d, &c, &a]);
        assert_eq!(history.step(Direction::Back), Some(a));
        assert_eq!(history.available(), (false, true));
        assert_eq!(history.step(Direction::Back), None);
    }
}
