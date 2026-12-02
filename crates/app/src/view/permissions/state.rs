//! The time and identity checks shared by pointer and keyboard answers.

use std::collections::HashMap;
use std::time::Instant;

use avcode_events::{PermissionId, RequestId, ThreadId};

use crate::thread::questions::DecisionId;

use crate::permission::allow_rule::SETTLING_TIME;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(in crate::view) struct Key {
    pub(in crate::view) thread: ThreadId,
    pub(in crate::view) permission: PermissionId,
}

impl Key {
    pub(in crate::view) fn new(thread: &ThreadId, permission: &PermissionId) -> Self {
        Self {
            thread: thread.clone(),
            permission: permission.clone(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Availability {
    Settling,
    Ready,
    Sending,
    Resolved,
}

#[derive(Default)]
pub(super) struct Answers(HashMap<Key, RequestId>);

impl Answers {
    pub(super) fn availability(&self, key: &Key, presented: Instant, now: Instant) -> Availability {
        if self.0.contains_key(key) {
            Availability::Sending
        } else if now.duration_since(presented) < SETTLING_TIME {
            Availability::Settling
        } else {
            Availability::Ready
        }
    }

    pub(super) fn start(
        &mut self,
        key: Key,
        presented: Instant,
        now: Instant,
        request: RequestId,
    ) -> bool {
        if self.availability(&key, presented, now) != Availability::Ready {
            return false;
        }
        self.0.insert(key, request);
        true
    }

    pub(super) fn reject(&mut self, thread: Option<&ThreadId>, request: RequestId) -> Option<Key> {
        let key = self.0.iter().find_map(|(key, pending)| {
            (*pending == request && thread.is_none_or(|thread| thread == &key.thread))
                .then(|| key.clone())
        })?;
        self.resolve(&key);
        Some(key)
    }

    pub(super) fn resolve(&mut self, key: &Key) {
        self.0.remove(key);
    }

    pub(super) fn retain(&mut self, thread: &ThreadId, pending: impl Fn(&PermissionId) -> bool) {
        self.0
            .retain(|key, _| &key.thread != thread || pending(&key.permission));
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::view) struct DecisionKey {
    pub(in crate::view) thread: ThreadId,
    pub(in crate::view) id: DecisionId,
}

#[derive(Default)]
pub(in crate::view) struct ThreadCard(Option<Presentation>);

#[derive(Debug, PartialEq, Eq)]
enum Presentation {
    Shown { key: DecisionKey, since: Instant },
    Resolved { key: DecisionKey, since: Instant },
}

impl ThreadCard {
    pub(in crate::view) fn clear(&mut self) {
        self.0 = None;
    }

    pub(in crate::view) fn invalidate(&mut self, thread: &ThreadId) {
        if matches!(self.0.as_ref(), Some(Presentation::Shown { key, .. }) if &key.thread == thread)
        {
            self.0 = None;
        }
    }
    pub(in crate::view) fn show(
        &mut self,
        next: Option<DecisionKey>,
        thread: Option<&ThreadId>,
        now: Instant,
        pending: impl Fn(&DecisionId) -> bool,
    ) {
        match &self.0 {
            Some(Presentation::Shown { key, .. }) if next.as_ref() == Some(key) => return,
            Some(Presentation::Shown { key, .. })
                if thread == Some(&key.thread) && !pending(&key.id) =>
            {
                self.0 = Some(Presentation::Resolved {
                    key: key.clone(),
                    since: now,
                });
                return;
            }
            Some(Presentation::Resolved { key, since })
                if thread == Some(&key.thread) && now.duration_since(*since) < SETTLING_TIME =>
            {
                return;
            }
            _ => {}
        }
        self.0 = next.map(|key| Presentation::Shown { key, since: now });
    }

    pub(in crate::view) fn value(&self) -> Option<(&DecisionKey, Instant, bool)> {
        self.0.as_ref().map(|presentation| match presentation {
            Presentation::Shown { key, since } => (key, *since, false),
            Presentation::Resolved { key, since } => (key, *since, true),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn key(id: &str) -> Key {
        Key::new(&ThreadId::new("thread"), &PermissionId::new(id))
    }

    #[test]
    fn a_refusal_waits_for_the_full_visible_interval() {
        let shown = Instant::now();
        let mut answers = Answers::default();
        assert!(!answers.start(key("first"), shown, shown, RequestId(1)));
        assert!(answers.start(key("first"), shown, shown + SETTLING_TIME, RequestId(2),));
    }

    #[test]
    fn answers_require_the_full_visible_interval_and_the_matching_rejection() {
        let first = key("first");
        let second = key("second");
        let shown = Instant::now();
        let ready = shown + SETTLING_TIME;
        let mut answers = Answers::default();
        for (elapsed, request, sent) in [
            (Duration::ZERO, RequestId(1), false),
            (
                SETTLING_TIME - Duration::from_millis(1),
                RequestId(1),
                false,
            ),
            (SETTLING_TIME, RequestId(1), true),
            (SETTLING_TIME, RequestId(2), false),
        ] {
            assert_eq!(
                answers.start(first.clone(), shown, shown + elapsed, request),
                sent
            );
        }
        assert_eq!(answers.reject(None, RequestId(2)), None);
        assert_eq!(
            answers.availability(&first, shown, ready),
            Availability::Sending
        );
        assert_eq!(
            answers.availability(&second, shown, ready),
            Availability::Ready
        );
        assert_eq!(
            answers.reject(Some(&first.thread), RequestId(1)),
            Some(first.clone())
        );
        assert!(answers.start(first.clone(), shown, ready, RequestId(3)));
        answers.resolve(&first);
        assert_eq!(answers.reject(None, RequestId(3)), None);
    }

    #[test]
    fn resolving_another_request_never_retargets_a_shown_card() {
        let [a, b, c] = ["a", "b", "c"].map(|id| DecisionKey {
            thread: ThreadId::new("thread"),
            id: DecisionId::Permission(PermissionId::new(id)),
        });
        let now = Instant::now();
        let later = now + SETTLING_TIME;
        let mut card = ThreadCard::default();
        card.show(Some(b.clone()), Some(&a.thread), now, |_| true);
        card.show(Some(b.clone()), Some(&a.thread), later, |id| id != &a.id);
        assert_eq!(card.value(), Some((&b, now, false)));
        card.show(Some(c.clone()), Some(&a.thread), later, |id| id == &c.id);
        assert_eq!(card.value(), Some((&b, later, true)));
        card.show(
            Some(c.clone()),
            Some(&a.thread),
            later + SETTLING_TIME,
            |_| true,
        );
        assert_eq!(card.value(), Some((&c, later + SETTLING_TIME, false)));
    }
}
