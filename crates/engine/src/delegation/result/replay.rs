//! Reconstructs an older assignment from bounded answer fragment state.

use avcode_events::{DelegationResult, Seq, StopReason, ThreadEvent};
use avcode_storage::{AssignmentScratch, StorageError};

use super::excerpt::Excerpt;
use super::{AnswerAction, answer_action, finish_excerpt};

pub(crate) struct ReplayExcerpt {
    fragments: AssignmentScratch,
    active: Option<String>,
    group: i64,
    starts_answer: bool,
}

impl ReplayExcerpt {
    pub(crate) fn open() -> Result<Self, StorageError> {
        Ok(Self {
            fragments: AssignmentScratch::open()?,
            active: None,
            group: 0,
            starts_answer: false,
        })
    }

    pub(crate) fn observe(&mut self, event: &ThreadEvent) -> Result<(), StorageError> {
        match answer_action(event) {
            AnswerAction::Item(id) => self.active = Some(id.to_owned()),
            AnswerAction::Chunk(text) => self.push(text)?,
            AnswerAction::Correct(id, text, continued) => self.correct(id, text, continued)?,
            AnswerAction::Retract(ids) => {
                for id in ids {
                    self.fragments.retract(id)?;
                    if self.active.as_ref() == Some(id) {
                        self.active = None;
                    }
                }
            }
            AnswerAction::Boundary => self.starts_answer = true,
            AnswerAction::Ignore => {}
        }
        Ok(())
    }

    fn push(&mut self, text: &str) -> Result<(), StorageError> {
        if std::mem::take(&mut self.starts_answer) {
            self.group += 1;
        }
        if let Some(last) = self.fragments.last()?
            && last.group == self.group
            && last.item == self.active
        {
            return self.save(last.index, last.state.as_deref(), text);
        }
        let mut excerpt = Excerpt::default();
        excerpt.push(text);
        self.fragments.push(
            self.group,
            self.active.as_deref(),
            &serde_json::to_vec(&excerpt)?,
        )
    }

    fn correct(&mut self, id: &str, text: &str, continued: bool) -> Result<(), StorageError> {
        let Some(first) = self.fragments.first(id)? else {
            if !continued && !text.is_empty() {
                self.active = Some(id.to_owned());
                self.push(text)?;
            }
            return Ok(());
        };
        if !continued {
            self.fragments.clear(id)?;
        }
        let old = if continued {
            first.state.as_deref()
        } else {
            None
        };
        self.save(first.index, old, text)
    }

    fn save(&self, index: i64, previous: Option<&[u8]>, text: &str) -> Result<(), StorageError> {
        let mut excerpt: Excerpt = previous
            .map(serde_json::from_slice)
            .transpose()?
            .unwrap_or_default();
        excerpt.push(text);
        let encoded = (!excerpt.is_empty())
            .then(|| serde_json::to_vec(&excerpt))
            .transpose()?;
        self.fragments.update(index, encoded.as_deref())
    }

    pub(crate) fn finish(
        self,
        reason: StopReason,
        end: Seq,
    ) -> Result<DelegationResult, StorageError> {
        let mut excerpt = Excerpt::default();
        self.fragments.last_group(|bytes| {
            excerpt.append(&serde_json::from_slice(bytes)?);
            Ok(())
        })?;
        Ok(finish_excerpt(excerpt, reason, Some(end)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::delegation::result::AnswerExcerpt;

    #[test]
    fn replay_keeps_the_same_excerpt_through_retractions_and_corrections() {
        let mut recorded = AnswerExcerpt::default();
        let mut replay = ReplayExcerpt::open().unwrap();
        for index in 0..500 {
            let id = format!("item-{}", index % 7);
            for event in [
                ThreadEvent::MessageItem { id: id.clone() },
                ThreadEvent::MessageChunk {
                    text: "🦀".repeat(1000),
                },
                ThreadEvent::ThoughtChunk {
                    text: "new answer".into(),
                },
                ThreadEvent::MessageCorrected {
                    id,
                    text: format!("corrected {index}"),
                    continued: false,
                },
                ThreadEvent::MessageChunk {
                    text: " tail".into(),
                },
                ThreadEvent::AnswerRetracted {
                    id: format!("item-{}", (index + 2) % 7),
                },
            ] {
                replay.observe(&event).unwrap();
                recorded.observe(&event);
            }
        }
        assert_eq!(
            replay.finish(StopReason::Completed, Seq(1)).unwrap(),
            recorded.finish(StopReason::Completed, Some(Seq(1)))
        );
    }
}
