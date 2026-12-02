//! Wording for the state of a turn, from its log times and local Stop command.

use avcode_events::{StopReason, TurnFailure};

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum State {
    Ready,
    Sending,
    Working,
    /// Running, with no word from the harness for a while.
    Stalled,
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

    /// A running turn the harness has said nothing about for a while.
    pub(crate) fn stalled(self, stalled: bool) -> Self {
        if stalled && self == Self::Working {
            Self::Stalled
        } else {
            self
        }
    }

    /// What waits, when more than one request holds the turn, or why a
    /// quiet turn is shown as stalled.
    pub(crate) fn waiting_detail(&self) -> Option<String> {
        match self {
            Self::Waiting(count) if *count > 1 => Some(format!("{count} requests wait for you")),
            Self::Stalled => Some(STALLED.into()),
            _ => None,
        }
    }

    pub(crate) fn label(&self) -> String {
        match self {
            Self::Ready => "Ready".into(),
            Self::Sending => "Sending…".into(),
            Self::Working => "Working".into(),
            Self::Stalled => "Stalled".into(),
            // The card by the composer asks; the strip only says the turn
            // is held, and how many wait when the card shows one of several.
            Self::Waiting(_) => "Paused".into(),
            Self::Stopping => "Stopping…".into(),
            Self::Settled => "Turn ended".into(),
            Self::SaveFailed => "Turn stopped".into(),
        }
    }
}

/// What a stalled turn means, and that Stop is there (decision record 0012).
pub(crate) const STALLED: &str =
    "No word from the harness for over a minute. It may still be working; Stop ends the turn.";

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

const HOUR: u64 = 3_600_000;
const DAY: u64 = 24 * HOUR;

/// A rule between two turns only where the day changed or more than an
/// hour passed.
pub(crate) fn needs_rule(before: u64, at: u64) -> bool {
    at / DAY != before / DAY || at.saturating_sub(before) > HOUR
}

/// The rule's words: the time, and the date when the day changed
/// ("Dec 1 · 08:00 UTC").
pub(crate) fn rule_label(before: u64, at: u64) -> String {
    if at / DAY == before / DAY {
        return time_label(at);
    }
    let (month, day) = month_day(at / DAY);
    format!("{month} {day} · {}", time_label(at))
}

/// The month's short name and the day for a count of days since 1970-01-01
/// (the civil calendar, after Howard Hinnant's `civil_from_days`).
fn month_day(days: u64) -> (&'static str, u64) {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let z = days + 719_468;
    let era_day = z % 146_097;
    let year_of_era = (era_day - era_day / 1460 + era_day / 36_524 - era_day / 146_096) / 365;
    let day_of_year = era_day - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted + 2) / 5 + 1;
    let month = if shifted < 10 {
        shifted + 3
    } else {
        shifted - 9
    };
    let name = usize::try_from(month - 1)
        .ok()
        .and_then(|index| MONTHS.get(index))
        .copied()
        .unwrap_or("");
    (name, day)
}

pub(crate) fn time_label(milliseconds: u64) -> String {
    let minutes = (milliseconds / 60_000) % (24 * 60);
    format!("{:02}:{:02} UTC", minutes / 60, minutes % 60)
}

pub(crate) struct Ending<'a> {
    pub(crate) title: &'static str,
    pub(crate) detail: Option<&'a str>,
    /// avcode's own words on what to do, after the harness's detail.
    pub(crate) advice: Option<&'static str>,
    pub(crate) next: Option<&'static str>,
    /// The turn's prompt can be sent again as it is, in one action.
    pub(crate) retry: bool,
    pub(crate) error: bool,
}

pub(crate) fn ending(reason: StopReason, detail: Option<&str>) -> Ending<'_> {
    let (title, next, advice) = if reason.is_interrupted(detail) {
        (
            "Turn interrupted",
            Some("Restore prompt to continue"),
            Some(INTERRUPTED),
        )
    } else {
        words(reason)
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
        advice,
        next,
        // Not after an interruption: the turn may have acted already.
        retry: !reason.is_interrupted(detail)
            && matches!(
                reason,
                StopReason::Failed | StopReason::Refusal | StopReason::UsageLimit
            ),
        error: matches!(
            reason,
            StopReason::Failed | StopReason::Refusal | StopReason::UsageLimit
        ),
    }
}

/// Why a failed turn that already ran a tool or answered offers no
/// one-click Retry: the same prompt could repeat what it did.
pub(crate) const ACTED: &str = "The turn had started work before it ended. Check what it \
     changed, then restore the prompt to send it again.";

/// Why a failed turn with nothing to show offers no one-click Retry: only
/// a failure before the harness started proves that nothing ran.
pub(crate) const UNKNOWN_WORK: &str = "avcode can’t tell whether the turn started work \
     before it ended. Check, then restore the prompt to send it again.";

/// A restored prompt sends the whole request again; actions it already
/// took may have finished.
const INTERRUPTED: &str =
    "Commands the turn started may have finished. Check before sending the same request again.";

fn words(reason: StopReason) -> (&'static str, Option<&'static str>, Option<&'static str>) {
    match reason {
        StopReason::Failed => ("Turn failed", Some("Restore prompt to retry"), None),
        StopReason::Cancelled => (
            "You stopped this turn",
            Some("Edit and resend prompt"),
            None,
        ),
        StopReason::Completed => ("Turn completed", None, None),
        StopReason::MaxTokens => (
            "The answer reached its length limit",
            Some("Edit and resend prompt"),
            Some("Ask for a shorter answer, or for the rest in a new message."),
        ),
        StopReason::ContextWindowExceeded => (
            "Too long for the model's context",
            Some("Restore prompt"),
            Some(
                "This message and the conversation so far don't fit the model's context. Send a \
                 shorter message, or start a new thread with what it needs to know.",
            ),
        ),
        StopReason::UsageLimit => (
            "Usage limit reached",
            Some("Restore prompt to retry"),
            Some("Send the prompt again once the limit resets."),
        ),
        StopReason::MaxTurnRequests => (
            "Request limit reached",
            Some("Edit and resend prompt"),
            None,
        ),
        StopReason::Refusal => (
            "The harness declined to continue",
            Some("Edit and resend prompt"),
            None,
        ),
        _ => ("Turn ended", Some("Edit and resend prompt"), None),
    }
}

/// Whether checking the harness again can settle the failure without
/// changing the prompt: the engine said the harness is signed out, that
/// discovery's record of it is stale, or that it must be updated (the
/// check finds the update). Older log entries carry no kind and offer none.
pub(crate) fn checks_again(reason: StopReason, failure: Option<TurnFailure>) -> bool {
    reason == StopReason::Failed
        && matches!(
            failure,
            Some(TurnFailure::SignIn | TurnFailure::DiscoveryStale | TurnFailure::UpdateNeeded)
        )
}

/// Whether the turn failed before anything reached the harness because
/// discovery's record of it is stale; avcode then checks by itself. Not
/// when discovery chose another installation (checking again chooses the
/// same) or the harness needs an update (it would find the same release).
pub(crate) fn refreshes_discovery(reason: StopReason, failure: Option<TurnFailure>) -> bool {
    reason == StopReason::Failed && failure == Some(TurnFailure::DiscoveryStale)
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
    fn a_rule_marks_a_new_day_or_a_long_pause_only() {
        let morning = 1_796_025_600_000; // 2026-11-30 08:00 UTC
        let cases = [
            (morning, morning + 59 * 60_000, false),
            (morning, morning + HOUR, false),
            (morning, morning + HOUR + 1, true),
            (morning + 15 * HOUR, morning + 16 * HOUR + 30 * 60_000, true),
            (
                morning + 15 * HOUR + 50 * 60_000,
                morning + 16 * HOUR + 10 * 60_000,
                true,
            ),
        ];
        for (before, at, rule) in cases {
            assert_eq!(needs_rule(before, at), rule, "{before} {at}");
        }
        assert_eq!(rule_label(morning, morning + 2 * HOUR), "10:00 UTC");
        assert_eq!(rule_label(morning, morning + DAY), "Dec 1 · 08:00 UTC");
    }

    #[test]
    fn days_since_1970_name_their_date() {
        assert_eq!(month_day(0), ("Jan", 1));
        assert_eq!(month_day(59), ("Mar", 1));
        assert_eq!(month_day(951_782_400_000 / DAY), ("Feb", 29));
        assert_eq!(month_day(1_796_025_600_000 / DAY), ("Nov", 30));
    }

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
    fn a_quiet_running_turn_is_stalled_and_says_that_stop_ends_it() {
        let stalled = State::new(true, false, 0, None).stalled(true);
        assert_eq!(stalled.label(), "Stalled");
        assert!(
            stalled
                .waiting_detail()
                .is_some_and(|detail| detail.contains("Stop"))
        );
        // A request that waits, or a stop under way, says more than silence.
        assert_eq!(
            State::new(true, false, 1, None).stalled(true),
            State::Waiting(1)
        );
        assert_eq!(
            State::new(true, true, 0, None).stalled(true),
            State::Stopping
        );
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
        assert!(
            recovered
                .advice
                .is_some_and(|advice| advice.contains("Check before"))
        );
        for (reason, retry) in [
            (StopReason::Failed, true),
            (StopReason::Refusal, true),
            (StopReason::UsageLimit, true),
            (StopReason::Interrupted, false),
            (StopReason::Cancelled, false),
            (StopReason::Completed, false),
            (StopReason::ContextWindowExceeded, false),
        ] {
            assert_eq!(ending(reason, None).retry, retry, "{reason:?}");
        }
    }

    #[test]
    fn each_limit_says_what_happened_and_what_helps() {
        let full = ending(StopReason::ContextWindowExceeded, None);
        assert!(full.title.contains("model's context"));
        // The cause can be the message itself: nothing says the thread is
        // finished.
        assert!(full.advice.is_some_and(
            |advice| advice.contains("shorter message") && !advice.contains("will fail")
        ));
        assert!(
            full.advice
                .is_some_and(|advice| advice.contains("new thread"))
        );
        assert_ne!(full.next, Some("Edit and resend prompt"));
        let long = ending(StopReason::MaxTokens, None);
        assert!(long.title.contains("length limit"));
        assert!(!long.title.contains("context"));
        let limited = ending(StopReason::UsageLimit, Some("Resets at 14:00."));
        assert_eq!(limited.title, "Usage limit reached");
        assert_eq!(limited.detail, Some("Resets at 14:00."));
        assert!(limited.error);
    }

    #[test]
    fn the_failure_kind_decides_check_again_and_the_automatic_check() {
        for (reason, failure, check, refresh) in [
            (StopReason::Failed, Some(TurnFailure::SignIn), true, false),
            (
                StopReason::Failed,
                Some(TurnFailure::DiscoveryStale),
                true,
                true,
            ),
            (
                StopReason::Failed,
                Some(TurnFailure::UpdateNeeded),
                true,
                false,
            ),
            (
                StopReason::Failed,
                Some(TurnFailure::SelectionChanged),
                false,
                false,
            ),
            (StopReason::Failed, Some(TurnFailure::Unknown), false, false),
            (StopReason::Failed, None, false, false),
            (
                StopReason::Cancelled,
                Some(TurnFailure::DiscoveryStale),
                false,
                false,
            ),
        ] {
            assert_eq!(checks_again(reason, failure), check, "{failure:?}");
            assert_eq!(refreshes_discovery(reason, failure), refresh, "{failure:?}");
        }
    }
}
