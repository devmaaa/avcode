//! Attributes each meta line to its own turn, using only replayed facts.

use std::collections::HashMap;
use std::sync::Arc;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ReplyMetadata {
    pub(crate) model: Option<Arc<str>>,
    pub(crate) working_directory: Option<Arc<str>>,
    pub(crate) duration_ms: Option<u64>,
}

#[derive(Debug, Default)]
pub(super) struct Turns {
    model: Option<Arc<str>>,
    working_directory: Option<Arc<str>>,
    current: Option<Open>,
    replies: HashMap<usize, ReplyMetadata>,
}

#[derive(Debug, Default)]
struct Open {
    started_at: Option<u64>,
    rerouted: bool,
    first_reply: Option<usize>,
    model: Option<Arc<str>>,
    working_directory: Option<Arc<str>>,
}

impl Turns {
    pub(super) fn open(&mut self, started_at: Option<u64>) {
        self.current = Some(Open {
            started_at,
            rerouted: false,
            first_reply: None,
            model: self.model.clone(),
            working_directory: self.working_directory.clone(),
        });
    }

    pub(super) fn context(&mut self, folder: Option<&str>, model: Option<&str>) -> Option<usize> {
        self.working_directory = folder.map(Arc::from);
        self.model = model.filter(|model| !model.is_empty()).map(Arc::from);
        let open = self.current.as_mut()?;
        open.working_directory.clone_from(&self.working_directory);
        if !open.rerouted {
            open.model.clone_from(&self.model);
        }
        let first = open.first_reply?;
        let reply = self.replies.get_mut(&first)?;
        reply.model.clone_from(&open.model);
        reply.working_directory.clone_from(&open.working_directory);
        Some(first)
    }

    pub(super) fn report_model(&mut self, model: Option<&str>) -> Option<usize> {
        self.model = model.filter(|model| !model.is_empty()).map(Arc::from);
        let open = self.current.as_mut()?;
        if open.rerouted {
            return None;
        }
        open.model.clone_from(&self.model);
        let first = open.first_reply?;
        self.replies.get_mut(&first)?.model.clone_from(&open.model);
        Some(first)
    }

    pub(super) fn reroute(&mut self, model: &str) -> Option<usize> {
        if self.current.is_none() {
            self.open(None);
        }
        let open = self.current.as_mut()?;
        open.rerouted = true;
        open.model = Some(Arc::from(model));
        let first = open.first_reply?;
        self.replies.get_mut(&first)?.model.clone_from(&open.model);
        Some(first)
    }

    pub(super) fn forget_model_choice(&mut self) {
        self.model = None;
    }

    pub(super) fn rebind(&mut self, folder: &str) {
        self.working_directory = Some(Arc::from(folder));
    }

    pub(super) fn reply(&mut self, index: usize) {
        if self.current.is_none() {
            self.open(None);
        }
        if let Some(open) = &mut self.current
            && open.first_reply.is_none()
        {
            open.first_reply = Some(index);
            self.replies.insert(
                index,
                ReplyMetadata {
                    model: open.model.clone(),
                    working_directory: open.working_directory.clone(),
                    duration_ms: None,
                },
            );
        }
    }

    pub(super) fn close(&mut self, ended_at: u64) {
        if let Some(open) = self.current.take()
            && let Some(start) = open.started_at.filter(|_| ended_at > 0)
            && let Some(reply) = open
                .first_reply
                .and_then(|index| self.replies.get_mut(&index))
        {
            reply.duration_ms = Some(ended_at.saturating_sub(start));
        }
    }

    pub(super) fn first_reply(&self) -> Option<usize> {
        self.current.as_ref()?.first_reply
    }

    pub(super) fn get(&self, index: usize) -> Option<&ReplyMetadata> {
        self.replies.get(&index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reroute_wins_within_its_turn_and_keeps_later_turns_independent() {
        let mut turns = Turns::default();
        turns.open(Some(1));
        turns.context(Some("/project"), Some("original"));
        turns.reply(1);
        assert_eq!(turns.reroute("routed"), Some(1));
        turns.report_model(Some("usual"));
        assert_eq!(turns.get(1).unwrap().model.as_deref(), Some("routed"));
        turns.close(3);
        turns.open(Some(4));
        turns.reply(2);
        assert_eq!(turns.get(2).unwrap().model.as_deref(), Some("usual"));
    }
}
