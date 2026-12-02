//! A delegated thread's state and one mark for each state, the same in the
//! sidebar, the Agents shelf and the Recessed Well. It comes from the
//! child's own summary ([`CardState::of_summary`]): while it works, its
//! activity, or Stopping once a stop reached its turn (`stop_requested`,
//! whoever asked for the stop); once its turn ended, how it ended (`last_turn_end`, the stop
//! reason the storage projection keeps when it ends a turn). So a child
//! reads the same whether or not its parent's thread is loaded. The well
//! reads the parent's record only for what the child's summary cannot say
//! (a delegation refused before it had a thread, a summary saved before
//! avcode kept the ending). Unread is separate information, never a state.

use avcode_events::{StopReason, ThreadActivity, ThreadSummary};

use super::CardState;
use crate::sidebar_status::Status;
use crate::theme::tokens::StateKind;

/// How a state's mark is drawn: each state has its own shape, so none is
/// told by colour alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shape {
    /// The attention dot with its halo.
    Attention,
    /// The ink ring of running work.
    Running,
    /// A short muted dash: ended, with no claim of how.
    Ended,
    /// A Lucide icon.
    Icon(&'static str),
}

/// A state's mark: its shape and the tone it takes its colour from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Mark {
    pub(crate) shape: Shape,
    pub(crate) tone: StateKind,
}

impl CardState {
    /// A delegated thread's state from its own summary: while it works or
    /// waits, its activity, or Stopping once a stop was requested; once its turn ended, how it ended
    /// (`ThreadSummary::last_turn_end`). A summary saved before avcode kept
    /// that reads as ended, with no claim of how.
    pub(crate) fn of_summary(child: &ThreadSummary) -> Self {
        match Status::of(child) {
            Status::Waiting => return Self::Waiting,
            Status::Stopping => return Self::Stopping,
            Status::Working | Status::Stalled => return Self::Working,
            _ => {}
        }
        match child.last_turn_end.map(|end| end.reason) {
            Some(StopReason::Completed) => Self::Done,
            Some(StopReason::Cancelled) => Self::Cancelled,
            Some(StopReason::Interrupted) => Self::Stopped,
            Some(StopReason::Failed) => Self::Failed,
            Some(
                StopReason::MaxTokens
                | StopReason::ContextWindowExceeded
                | StopReason::UsageLimit
                | StopReason::MaxTurnRequests,
            ) => Self::Limited,
            Some(StopReason::Refusal) => Self::Declined,
            // A save failure marks the summary failed without a turn end.
            None | Some(StopReason::Unknown) if child.activity == ThreadActivity::Failed => {
                Self::Failed
            }
            // No turn has ended yet: the thread was just made.
            None if child.last_attention_seq.is_none() => Self::Starting,
            None | Some(StopReason::Unknown) => Self::Ended,
        }
    }

    pub(crate) fn mark(self) -> Mark {
        let (shape, tone) = match self {
            Self::Asked | Self::Waiting => (Shape::Attention, StateKind::Attention),
            Self::Starting | Self::Working | Self::Stopping => (Shape::Running, StateKind::Working),
            Self::Done => (Shape::Icon("icons/circle-check.svg"), StateKind::Success),
            Self::Failed | Self::Refused => (Shape::Icon("icons/circle-x.svg"), StateKind::Failure),
            Self::Stopped => (Shape::Icon("icons/circle-pause.svg"), StateKind::Attention),
            Self::Cancelled => (Shape::Icon("icons/ban.svg"), StateKind::Neutral),
            Self::Limited => (Shape::Icon("icons/circle-alert.svg"), StateKind::Attention),
            // An open hand: the harness held back, not a failure's cross.
            Self::Declined => (Shape::Icon("icons/hand.svg"), StateKind::Neutral),
            Self::Ended => (Shape::Ended, StateKind::Neutral),
        };
        Mark { shape, tone }
    }
}

#[cfg(test)]
mod tests {
    use avcode_events::{DriverSpec, Harness, ThreadActivity, ThreadId, ThreadInfo};

    use super::*;

    #[test]
    fn a_thread_whose_first_turn_has_not_ended_is_starting() {
        let fresh = child(ThreadActivity::Idle, None);
        assert_eq!(fresh.last_attention_seq, None);
        assert_eq!(CardState::of_summary(&fresh), CardState::Starting);
    }

    #[test]
    fn declined_and_failed_differ_in_shape_and_tone() {
        let (declined, failed) = (CardState::Declined.mark(), CardState::Failed.mark());
        assert_ne!(declined.shape, failed.shape);
        assert_ne!(declined.tone, failed.tone);
        assert_ne!(declined.shape, CardState::Cancelled.mark().shape);
    }

    #[test]
    fn every_ended_state_has_its_own_shape() {
        let ended = [
            CardState::Done,
            CardState::Failed,
            CardState::Stopped,
            CardState::Cancelled,
            CardState::Ended,
            CardState::Limited,
            CardState::Declined,
        ];
        for (index, a) in ended.iter().enumerate() {
            for b in &ended[index + 1..] {
                assert_ne!(a.mark().shape, b.mark().shape, "{a:?} {b:?}");
            }
        }
        for state in [
            CardState::Asked,
            CardState::Starting,
            CardState::Working,
            CardState::Waiting,
            CardState::Stopping,
            CardState::Refused,
        ] {
            let _ = state.mark();
        }
    }

    fn child(activity: ThreadActivity, end: Option<StopReason>) -> ThreadSummary {
        let mut child = ThreadSummary::new(
            ThreadInfo {
                id: ThreadId::new("c"),
                parent: Some(ThreadId::new("p")),
                driver: DriverSpec::Codex,
            },
            "Check".into(),
            0,
        );
        child.delegated_harness = Some(Harness::Codex);
        child.activity = activity;
        child.last_turn_end = end.map(|reason| avcode_events::TurnEnding {
            reason,
            origin: None,
        });
        child
    }

    #[test]
    fn how_the_last_turn_ended_decides_and_unread_is_not_a_state() {
        use StopReason::*;
        use ThreadActivity::{Failed as Fails, Idle, Interrupted as Cut, Running};
        let cases = [
            (Running, None, CardState::Working),
            (
                ThreadActivity::WaitingForPermission,
                None,
                CardState::Waiting,
            ),
            (Idle, Some(Completed), CardState::Done),
            (Cut, Some(Cancelled), CardState::Cancelled),
            (Cut, Some(Interrupted), CardState::Stopped),
            (Fails, Some(Failed), CardState::Failed),
            (Idle, Some(MaxTokens), CardState::Limited),
            (Idle, Some(ContextWindowExceeded), CardState::Limited),
            (Idle, Some(UsageLimit), CardState::Limited),
            (Idle, Some(MaxTurnRequests), CardState::Limited),
            (Idle, Some(Refusal), CardState::Declined),
            (Idle, Some(Unknown), CardState::Ended),
            // Saved before avcode kept the ending (a turn did end): no
            // claim of how.
            (Idle, None, CardState::Ended),
            (Cut, None, CardState::Ended),
            (Fails, None, CardState::Failed),
        ];
        for (activity, end, state) in cases {
            for unread in [false, true] {
                let mut summary = child(activity, end);
                summary.unread = unread;
                summary.last_attention_seq = Some(avcode_events::Seq(3));
                assert_eq!(
                    CardState::of_summary(&summary),
                    state,
                    "{activity:?} {end:?}"
                );
            }
        }
    }
}
