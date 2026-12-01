//! Wording for the state of a turn, from its log times and local Stop command.

use avcode_events::StopReason;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum State {
    Ready,
    Sending,
    Working,
    Waiting(usize),
    Stopping,
    Settled,
    SaveFailed,
}

impl State {
    pub(crate) fn new(running: bool, stopping: bool, pending: usize, elapsed: Option<u64>) -> Self {
        match (running, stopping, pending, elapsed) {
            (true, true, _, _) => Self::Stopping,
            (true, _, count, _) if count > 0 => Self::Waiting(count),
            (true, _, _, _) => Self::Working,
            (false, _, _, Some(_)) => Self::Settled,
            _ => Self::Ready,
        }
    }

    /// What waits, when more than one request holds the turn.
    pub(crate) fn waiting_detail(&self) -> Option<String> {
        match self {
            Self::Waiting(count) if *count > 1 => Some(format!("{count} requests wait for you")),
            _ => None,
        }
    }

    pub(crate) fn label(&self) -> String {
        match self {
            Self::Ready => "Ready".into(),
            Self::Sending => "Sending…".into(),
            Self::Working => "Working".into(),
            // The card by the composer asks; the strip only says the turn
            // is held, and how many wait when the card shows one of several.
            Self::Waiting(_) => "Paused".into(),
            Self::Stopping => "Stopping…".into(),
            Self::Settled => "Turn ended".into(),
            Self::SaveFailed => "Turn stopped".into(),
        }
    }
}

pub(crate) fn elapsed_label(milliseconds: u64) -> String {
    let seconds = milliseconds / 1000;
    if seconds == 0 {
        "<1s".into()
    } else if seconds < 60 {
        format!("{seconds}s")
    } else if seconds < 3600 {
        format!("{}m {:02}s", seconds / 60, seconds % 60)
    } else {
        format!("{}h {:02}m", seconds / 3600, (seconds / 60) % 60)
    }
}

pub(crate) fn time_label(milliseconds: u64) -> String {
    let minutes = (milliseconds / 60_000) % (24 * 60);
    format!("{:02}:{:02} UTC", minutes / 60, minutes % 60)
}

pub(crate) struct Ending<'a> {
    pub(crate) title: &'static str,
    pub(crate) detail: Option<&'a str>,
    pub(crate) next: Option<&'static str>,
    pub(crate) error: bool,
}

pub(crate) fn ending(reason: StopReason, detail: Option<&str>) -> Ending<'_> {
    let (title, next) = if reason.is_interrupted(detail) {
        ("Turn interrupted", Some("Restore prompt to continue"))
    } else {
        match reason {
            StopReason::Failed => ("Turn failed", Some("Restore prompt to retry")),
            StopReason::Cancelled => ("You stopped this turn", Some("Edit and resend prompt")),
            StopReason::Completed => ("Turn completed", None),
            StopReason::MaxTokens => ("Token limit reached", Some("Edit and resend prompt")),
            StopReason::MaxTurnRequests => {
                ("Request limit reached", Some("Edit and resend prompt"))
            }
            StopReason::Refusal => (
                "The harness declined to continue",
                Some("Edit and resend prompt"),
            ),
            _ => ("Turn ended", Some("Edit and resend prompt")),
        }
    };
    Ending {
        title,
        detail: detail.filter(|detail| !detail.is_empty()).or({
            if reason.is_interrupted(detail) {
                Some("The app closed before this turn finished.")
            } else {
                None
            }
        }),
        next,
        error: matches!(reason, StopReason::Failed | StopReason::Refusal),
    }
}

pub(crate) fn stop_origin_label(origin: avcode_events::StopOrigin) -> Option<&'static str> {
    use avcode_events::StopOrigin;
    Some(match origin {
        StopOrigin::Person => "Stopped by you in this thread",
        StopOrigin::SubtreeStop => "Stopped with the parent thread’s subtree",
        StopOrigin::CancelledDelegation => "Stopped when the delegation was cancelled",
        StopOrigin::Unknown => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stopping_takes_priority_until_the_turn_settles() {
        assert_eq!(State::new(true, true, 2, None).label(), "Stopping…");
        assert_eq!(State::new(false, true, 2, Some(700)).label(), "Turn ended");
        let waiting = State::new(true, false, 2, None);
        assert_eq!(waiting.label(), "Paused");
        assert_eq!(
            waiting.waiting_detail().as_deref(),
            Some("2 requests wait for you")
        );
        assert_eq!(State::new(true, false, 1, None).waiting_detail(), None);
    }

    #[test]
    fn elapsed_ranges_are_stable() {
        assert_eq!(elapsed_label(0), "<1s");
        assert_eq!(elapsed_label(59_999), "59s");
        assert_eq!(elapsed_label(60_000), "1m 00s");
        assert_eq!(elapsed_label(3_661_000), "1h 01m");
    }

    #[test]
    fn recovered_old_and_new_logs_offer_continuing() {
        let old = ending(
            StopReason::Cancelled,
            Some("The previous turn was interrupted before it could finish."),
        );
        let recovered = ending(StopReason::Interrupted, None);
        assert_eq!(old.title, recovered.title);
        assert_eq!(old.next, recovered.next);
        assert_eq!(
            ending(StopReason::Cancelled, None).title,
            "You stopped this turn"
        );
        assert_eq!(
            ending(StopReason::Failed, None).next,
            Some("Restore prompt to retry")
        );
    }
}
