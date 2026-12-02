//! Human-facing delegation states, shared by cards and the composer.

use avcode_events::{
    DelegationError, DelegationErrorCode as Code, DelegationOutcome as Outcome, DelegationRefusal,
    DelegationState as State, ThreadActivity, ThreadSummary,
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
    /// Its turn was interrupted when avcode quit or crashed.
    Stopped,
    /// Cancelled by the person, by its parent's stop or by a cancelled
    /// delegation.
    Cancelled,
    Refused,
    /// Its turn stopped at a length, context, usage or request limit.
    Limited,
    /// The harness declined to continue.
    Declined,
    /// Its turn ended, and the app does not know how: what a delegated
    /// thread's own summary can say ([`CardState::of_summary`]).
    Ended,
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
            Self::Stopped => "Interrupted",
            Self::Cancelled => "Cancelled",
            Self::Refused => "Refused",
            Self::Limited => "Limit reached",
            Self::Declined => "Declined",
            Self::Ended => "Ended",
        }
    }

    pub(crate) fn stays_visible(self) -> bool {
        !matches!(
            self,
            Self::Done
                | Self::Cancelled
                | Self::Stopped
                | Self::Ended
                | Self::Limited
                | Self::Declined
        )
    }

    /// Whether the thread's turn is over: nothing is left to cancel.
    pub(crate) fn ended(self) -> bool {
        matches!(
            self,
            Self::Done
                | Self::Failed
                | Self::Stopped
                | Self::Cancelled
                | Self::Refused
                | Self::Limited
                | Self::Declined
                | Self::Ended
        )
    }

    pub(crate) fn can_cancel(self) -> bool {
        matches!(
            self,
            Self::Asked | Self::Starting | Self::Working | Self::Waiting
        )
    }
}

impl Delegation {
    /// What the well shows of this delegation: once it has a thread whose
    /// summary the app holds, that summary's state through the one mapping
    /// the sidebar and the Agents shelf use ([`CardState::of_summary`]), so
    /// the three never disagree; the parent's record only before that.
    pub(crate) fn card_state(&self, child: Option<&ThreadSummary>) -> CardState {
        match child.filter(|_| self.link.is_some()) {
            Some(child) if !matches!(self.state, Some(State::Rejected { .. })) => {
                let state = CardState::of_summary(child);
                // The parent recorded a stop the child's summary cannot know:
                // while the child still runs, it is stopping.
                if self.state == Some(State::Stopping) && !state.ended() {
                    CardState::Stopping
                } else {
                    state
                }
            }
            _ => self.recorded_state(child),
        }
    }

    /// Whether the delegation can still be cancelled: the parent's record
    /// allows it, and the thread's turn is not over (a row never offers
    /// Cancel beside a word that says it ended).
    pub(crate) fn cancellable(&self, child: Option<&ThreadSummary>) -> bool {
        self.recorded_state(child).can_cancel() && !self.card_state(child).ended()
    }

    /// The state the parent's record gives: what decides whether the
    /// delegation can still be cancelled, and what the well shows before
    /// the app holds the thread's summary.
    pub(crate) fn recorded_state(&self, child: Option<&ThreadSummary>) -> CardState {
        match &self.state {
            Some(State::Rejected { .. }) => CardState::Refused,
            Some(State::Settled { result }) => match result.outcome {
                Outcome::Completed => CardState::Done,
                Outcome::Cancelled => CardState::Cancelled,
                Outcome::Interrupted => CardState::Stopped,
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
                    | ThreadActivity::Stalled
                    | ThreadActivity::WaitingForPermission
                    | ThreadActivity::WaitingForQuestion
            )
            || overview.results_waiting == 0
            || self.index.in_flight > 0
        {
            return false;
        }
        overview.unfinished == 0 || !self.index.ready.is_empty()
    }

    /// The titles of the delegations still running, in request order.
    pub(crate) fn waiting_titles(&self) -> impl Iterator<Item = &str> {
        self.index.live.values().filter_map(|id| {
            let card = self.get(id)?;
            if !matches!(card.state, Some(State::Running | State::Stopping)) {
                return None;
            }
            Some(card.request.as_ref()?.title.as_str())
        })
    }

    pub(crate) fn has_recovered_results(&self) -> bool {
        !self.index.recovered.is_empty()
    }

    #[cfg(test)]
    pub(crate) fn has_deferred_wake(&self) -> bool {
        self.held_wake_label().is_some()
    }

    pub(crate) fn held_wake_label(&self) -> Option<&'static str> {
        self.index
            .held
            .iter()
            .filter_map(|id| self.wakes.get(id))
            .filter(|wake| wake.delegations.iter().any(|id| !self.was_delivered(id)))
            .max_by_key(|wake| (wake.cohort.0, wake.turn.map(|turn| turn.0), &wake.id.0))
            .and_then(super::wake::label)
    }

    fn was_delivered(&self, id: &avcode_events::DelegationId) -> bool {
        self.index.delivered.contains(id)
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
