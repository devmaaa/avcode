//! Presentation and replay state for the shared permission review.

use std::{cell::RefCell, rc::Rc, time::Instant};

use avcode_events::{PermissionId, Seq, ToolCall};

use super::{ThreadTab, decisions::PermissionEvidence};
use crate::permission::allow_rule::{Presentation, Presented};
use crate::permission::full_input::{FullInput, Progress, Saved};
use crate::permission::subject::{self, History, Review};

type InputRevision = Option<(Saved, Progress)>;

/// Only the last one or two distinct presentations of immutable evidence
/// exist: the log's input and the saved input when it has been read back.
#[derive(Default)]
pub(super) struct ReviewCache(RefCell<Option<(InputRevision, Rc<Review>)>>);

impl ReviewCache {
    fn get(
        &self,
        input: Option<&FullInput>,
        build: impl FnOnce() -> Option<Review>,
    ) -> Option<Rc<Review>> {
        let revision = input.map(FullInput::revision);
        let mut cached = self.0.borrow_mut();
        if let Some((previous, review)) = cached.as_ref()
            && *previous == revision
        {
            return Some(review.clone());
        }
        let review = Rc::new(build()?);
        *cached = Some((revision, review.clone()));
        Some(review)
    }
}

impl ThreadTab {
    pub(crate) fn permission_review(&self, id: &PermissionId) -> Option<Rc<Review>> {
        match self.decisions.reviews.get(id) {
            Some(PermissionEvidence::Ready {
                copy,
                version,
                other_waiting,
                review,
                ..
            }) => {
                let input = self.permission_inputs.get(id);
                review.get(input, || {
                    subject::review_evidence(
                        copy,
                        id,
                        if version.is_some() {
                            History::Current
                        } else {
                            History::Unavailable
                        },
                        input,
                        version.map(|version| (version, *other_waiting)),
                    )
                })
            }
            state => {
                let pending = self.decisions.permission(id)?;
                Some(Rc::new(Review::unavailable(
                    &pending.title,
                    !matches!(state, Some(PermissionEvidence::Unavailable { .. })),
                )))
            }
        }
    }

    pub(crate) fn permission_evidence(&self, id: &PermissionId) -> Option<&ToolCall> {
        let PermissionEvidence::Ready { copy, .. } = self.decisions.reviews.get(id)? else {
            return None;
        };
        copy.permission_tool(id)
    }

    pub(crate) fn saved_permission_input(&self, id: &PermissionId) -> Option<Saved> {
        let PermissionEvidence::Ready { scope_start, .. } = self.decisions.reviews.get(id)? else {
            return None;
        };
        let saved = Saved::of(self.permission_evidence(id)?)?;
        saved
            .entries()
            .iter()
            .all(|at| at >= scope_start)
            .then_some(saved)
    }

    pub(crate) fn permission_evidence_version(&self, id: &PermissionId) -> Option<Seq> {
        let PermissionEvidence::Ready { version, .. } = self.decisions.reviews.get(id)? else {
            return None;
        };
        *version
    }

    pub(crate) fn permission_presented(&self, id: &PermissionId) -> Option<Presented> {
        let drawn = self.conversation.presented.take();
        self.conversation.presented.set(drawn.clone());
        drawn.and_then(|(drawn, presented)| (&drawn == id).then_some(presented))
    }

    pub(crate) fn present_permission(
        &self,
        id: &PermissionId,
        review: &Review,
        presentation: Presentation,
        now: Instant,
    ) -> Option<Presented> {
        let presented = review.present(self.permission_presented(id), presentation, now);
        if let Some(presented) = presented {
            self.conversation
                .presented
                .set(Some((id.clone(), presented)));
        }
        presented
    }
}
