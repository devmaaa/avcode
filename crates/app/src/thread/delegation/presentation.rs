//! Human-facing delegation states, shared by cards and the composer.

use avcode_events::{
    DelegationError, DelegationErrorCode as Code, DelegationOutcome as Outcome, DelegationRefusal,
    DelegationState as State, ThreadActivity, ThreadSummary, WakeState,
};

use super::{Delegation, Delegations};

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub(crate) enum CardState {
    Asked,
    Starting,
    Working,
    Waiting,
    Stopping,
    Done,
    Failed,
    Stopped,
    Cancelled,
    Refused,
}

impl CardState {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Asked => "Asked",
            Self::Starting => "Starting",
            Self::Working => "Working",
            Self::Waiting => "Waiting for you",
            Self::Stopping => "Stopping",
            Self::Done => "Done",
            Self::Failed => "Failed",
            Self::Stopped => "Stopped",
            Self::Cancelled => "Cancelled",
            Self::Refused => "Refused",
        }
    }

    pub(crate) fn stays_visible(self) -> bool {
        !matches!(self, Self::Done | Self::Cancelled | Self::Stopped)
    }

    pub(crate) fn can_cancel(self) -> bool {
        matches!(
            self,
            Self::Asked | Self::Starting | Self::Working | Self::Waiting
        )
    }
}

impl Delegation {
    pub(crate) fn card_state(&self, child: Option<&ThreadSummary>) -> CardState {
        match &self.state {
            Some(State::Rejected { .. }) => CardState::Refused,
            Some(State::Settled { result }) => match result.outcome {
                Outcome::Completed => CardState::Done,
                Outcome::Cancelled if !self.stopped_by_parent => CardState::Cancelled,
                Outcome::Cancelled | Outcome::Interrupted => CardState::Stopped,
                Outcome::Failed | Outcome::Unknown => CardState::Failed,
            },
            Some(State::Stopping) => CardState::Stopping,
            Some(State::Running)
                if child.is_some_and(|child| crate::sidebar_status::waiting_count(child) > 0) =>
            {
                CardState::Waiting
            }
            Some(State::Running) => match child.map(|child| child.activity) {
                Some(ThreadActivity::WaitingForPermission | ThreadActivity::WaitingForQuestion) => {
                    CardState::Waiting
                }
                Some(ThreadActivity::Failed) => CardState::Failed,
                Some(ThreadActivity::Interrupted) => CardState::Stopped,
                Some(ThreadActivity::Idle) | None => CardState::Starting,
                _ => CardState::Working,
            },
            _ if self.link.is_some() => CardState::Starting,
            _ => CardState::Asked,
        }
    }
}

impl Delegations {
    pub(crate) fn waiting_line(unfinished: usize) -> Option<String> {
        match unfinished {
            0 => None,
            1 => Some("Waiting for 1 delegated thread".into()),
            count => Some(format!("Waiting for {count} delegated threads")),
        }
    }

    pub(crate) fn ready_to_deliver(&self, owner: &ThreadSummary, running: bool) -> bool {
        let Some(overview) = owner.delegations else {
            return false;
        };
        if owner.archived
            || running
            || matches!(
                owner.activity,
                ThreadActivity::Running
                    | ThreadActivity::WaitingForPermission
                    | ThreadActivity::WaitingForQuestion
            )
            || overview.results_waiting == 0
            || self.wakes.values().any(|wake| wake.state.in_flight())
        {
            return false;
        }
        if overview.unfinished == 0 {
            return true;
        }
        self.ordered().any(|(id, card)| self.ready_result(id, card))
    }

    fn ready_result(&self, id: &avcode_events::DelegationId, card: &Delegation) -> bool {
        let Some(request) = &card.request else {
            return false;
        };
        matches!(card.state, Some(State::Settled { .. }))
            && !self
                .wakes
                .values()
                .any(|wake| wake.state == WakeState::Delivered && wake.delegations.contains(id))
            && self.ordered().all(|(_, other)| {
                other
                    .request
                    .as_ref()
                    .is_none_or(|other| other.cohort != request.cohort)
                    || other.settled()
            })
    }

    pub(crate) fn waiting_titles(&self) -> impl Iterator<Item = &str> {
        self.ordered().filter_map(|(_, card)| {
            if !matches!(card.state, Some(State::Running | State::Stopping)) {
                return None;
            }
            Some(card.request.as_ref()?.title.as_str())
        })
    }

    pub(crate) fn has_recovered_results(&self) -> bool {
        self.ordered().any(|(id, card)| {
            matches!(&card.state, Some(State::Settled { result }) if result.outcome == Outcome::Interrupted)
                && !self.was_delivered(id)
        })
    }

    #[cfg(test)]
    pub(crate) fn has_deferred_wake(&self) -> bool {
        self.held_wake_label().is_some()
    }

    pub(crate) fn held_wake_label(&self) -> Option<&'static str> {
        self.wakes
            .values()
            .filter(|wake| {
                matches!(wake.state, WakeState::Deferred | WakeState::Failed)
                    && wake.delegations.iter().any(|id| !self.was_delivered(id))
            })
            .max_by_key(|wake| (wake.cohort.0, wake.turn.map(|turn| turn.0), &wake.id.0))
            .and_then(super::wake::label)
    }

    fn was_delivered(&self, id: &avcode_events::DelegationId) -> bool {
        self.wakes
            .values()
            .any(|wake| wake.state == WakeState::Delivered && wake.delegations.contains(id))
    }
}

pub(crate) fn refusal(error: &DelegationError, mode: avcode_events::PermissionMode) -> &str {
    if let Some(reason) = error.refusal.and_then(typed_refusal) {
        return reason;
    }
    match error.code {
        Code::LimitReached if !error.message.is_empty() => &error.message,
        Code::LimitReached => "The delegation limit was reached.",
        Code::HarnessUnavailable => "The selected harness is unavailable.",
        Code::ModelUnsupported => "The selected harness does not support this model.",
        Code::PermissionCeiling if mode == avcode_events::PermissionMode::ReadOnly => {
            "Read only mode does not allow delegation."
        }
        Code::PermissionCeiling => "Permission to start this thread was denied.",
        Code::PersonRefused => "The person declined this assignment.",
        Code::StorageUnavailable => "avcode could not save the delegation.",
        Code::NoActiveTurn => "The parent turn ended before this thread could start.",
        Code::InvalidArgument => "The delegation request was incomplete or invalid.",
        Code::RequestConflict => "The request ID was already used for another assignment.",
        Code::NotFound | Code::Unknown => "avcode could not start this delegated thread.",
    }
}

fn typed_refusal(cause: DelegationRefusal) -> Option<&'static str> {
    use DelegationRefusal::*;
    Some(match cause {
        Depth => "Only a root thread can delegate work.",
        PerRoot => "This parent reached its limit of unfinished delegated threads.",
        AppWide => "avcode reached its limit of running delegated threads.",
        PerHarness => "This harness reached its limit of running delegated threads.",
        PerCohort => "This turn and its result turns reached their delegation limit.",
        HarnessUnavailable => "The selected harness is unavailable.",
        ModelUnsupported => "The selected harness does not support this model.",
        PermissionCeiling => "The requested permission mode exceeds the parent thread’s limit.",
        StorageUnavailable => "avcode could not save the delegation.",
        Person => "You declined to start this delegated thread.",
        ReadOnly => "Read only mode does not allow delegation.",
        Unknown => return None,
    })
}
