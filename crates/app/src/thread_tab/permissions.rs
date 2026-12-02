//! Presentation and replay state for the shared permission review.

use std::time::Instant;

use avcode_events::{PermissionId, Seq, ToolCall};

use super::{ThreadTab, decisions::PermissionEvidence};
use crate::permission::allow_rule::{Presentation, Presented};
use crate::permission::subject::{self, History, Review};

impl ThreadTab {
    pub(crate) fn permission_review(&self, id: &PermissionId) -> Option<Review> {
        match self.decisions.reviews.get(id) {
            Some(PermissionEvidence::Ready {
                copy,
                version,
                other_waiting,
            }) => subject::review_evidence(
                copy,
                id,
                if version.is_some() {
                    History::Current
                } else {
                    History::Unavailable
                },
                self.permission_inputs.get(id),
                version.map(|version| (version, *other_waiting)),
            ),
            state => {
                let pending = self.decisions.permission(id)?;
                Some(Review::unavailable(
                    &pending.title,
                    !matches!(state, Some(PermissionEvidence::Unavailable)),
                ))
            }
        }
    }

    pub(crate) fn permission_evidence(&self, id: &PermissionId) -> Option<&ToolCall> {
        let PermissionEvidence::Ready { copy, .. } = self.decisions.reviews.get(id)? else {
            return None;
        };
        copy.permission_tool(id)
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
