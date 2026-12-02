//! A plain line about the account's usage limits, from the typed windows a
//! harness reports, once one is nearly used up.

use avcode_events::{UsageLimits, UsageWindow};

use crate::conversation::turn;

/// From this share of a window on, the composer mentions it.
const NEARLY_USED_PERCENT: f64 = 80.;

/// The line for the most used window at or past the threshold, or `None`.
/// `now_ms` places the reset time: a window whose reset time has passed has
/// reset, so it says nothing. A window with a reset time and no share (as
/// Claude Code reports a reached limit) is used up until then.
pub(crate) fn notice(limits: &UsageLimits, now_ms: u64) -> Option<String> {
    let (window, used) = current(limits, now_ms)
        .filter_map(|window| used(window).map(|used| (window, used)))
        .filter(|(_, used)| *used >= NEARLY_USED_PERCENT)
        .max_by(|(_, a), (_, b)| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))?;
    let used = used.clamp(0., 100.).round();
    let name = window_name(window);
    let mut line = if used >= 100. {
        format!("The harness reports its {name}usage limit is used up.")
    } else {
        format!("The harness reports {used:.0}% of its {name}usage limit used.")
    };
    if let Some(reset) = window.reset_at_ms.filter(|&reset| reset > now_ms) {
        line.push_str(&format!(" It resets {}.", reset_label(now_ms, reset)));
    }
    Some(line)
}

/// When the limit a turn ran into resets: the latest future reset among
/// the used-up windows, else among all, in words; `None` when no reported
/// reset is still ahead.
pub(crate) fn reset(limits: &UsageLimits, now_ms: u64) -> Option<String> {
    let ahead = || current(limits, now_ms).filter_map(|window| window.reset_at_ms);
    let used_up = current(limits, now_ms)
        .filter(|window| used(window).is_some_and(|used| used >= 100.))
        .filter_map(|window| window.reset_at_ms)
        .max();
    let reset = used_up.or_else(|| ahead().max())?;
    Some(format!(
        "The harness says it resets {}.",
        reset_label(now_ms, reset)
    ))
}

/// The next instant a window resets after `now_ms`: its notice changes
/// then, so the window wakes then and not before.
pub(crate) fn next_reset(limits: &UsageLimits, now_ms: u64) -> Option<u64> {
    [limits.primary.as_ref(), limits.secondary.as_ref()]
        .into_iter()
        .flatten()
        .filter_map(|window| window.reset_at_ms)
        .filter(|&reset| reset > now_ms)
        .min()
}

/// The windows that have not reset yet.
fn current(limits: &UsageLimits, now_ms: u64) -> impl Iterator<Item = &UsageWindow> {
    [limits.primary.as_ref(), limits.secondary.as_ref()]
        .into_iter()
        .flatten()
        .filter(move |window| window.reset_at_ms.is_none_or(|reset| reset > now_ms))
}

/// The share of a window used: as reported, or all of it when only a
/// reset time was reported.
fn used(window: &UsageWindow) -> Option<f64> {
    match window.used_percent {
        Some(used) if used.is_finite() => Some(used),
        Some(_) => None,
        None => window.reset_at_ms.map(|_| 100.),
    }
}

fn window_name(window: &UsageWindow) -> String {
    match window.window_minutes {
        Some(10_080) => "weekly ".into(),
        Some(1_440) => "daily ".into(),
        Some(minutes) if minutes >= 60 && minutes % 60 == 0 => format!("{}-hour ", minutes / 60),
        Some(minutes) if minutes > 0 => format!("{minutes}-minute "),
        _ => String::new(),
    }
}

fn reset_label(now_ms: u64, reset_ms: u64) -> String {
    let label = turn::rule_label(now_ms, reset_ms);
    if label.contains('·') {
        format!("on {label}")
    } else {
        format!("at {label}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_wakes_at_the_next_reset_and_not_before() {
        let limits = UsageLimits {
            primary: window(100., 300, Some(NOON + HOUR)),
            secondary: window(85., 10_080, Some(NOON + 3 * HOUR)),
        };
        for (now, next) in [
            (NOON, Some(NOON + HOUR)),
            (NOON + HOUR - 1, Some(NOON + HOUR)),
            (NOON + HOUR, Some(NOON + 3 * HOUR)),
            (NOON + 3 * HOUR, None),
        ] {
            assert_eq!(next_reset(&limits, now), next, "{now}");
        }
        assert!(notice(&limits, NOON + HOUR - 1).is_some_and(|line| line.contains("used up")));
        assert!(notice(&limits, NOON + HOUR).is_some_and(|line| line.contains("85%")));
    }

    const NOON: u64 = 1_796_040_000_000; // 2026-11-30 12:00 UTC
    const HOUR: u64 = 3_600_000;

    fn window(used: f64, minutes: u64, reset: Option<u64>) -> Option<UsageWindow> {
        Some(UsageWindow {
            used_percent: Some(used),
            window_minutes: Some(minutes),
            reset_at_ms: reset,
        })
    }

    #[test]
    fn a_nearly_used_window_reads_as_a_share_and_a_reset_time() {
        for (primary, secondary, expected) in [
            (window(40., 300, None), None, None),
            (
                window(85.4, 300, Some(NOON + 2 * HOUR)),
                window(30., 10_080, None),
                Some(
                    "The harness reports 85% of its 5-hour usage limit used. It resets at 14:00 UTC.",
                ),
            ),
            (
                window(81., 300, None),
                window(97., 10_080, Some(NOON + 30 * HOUR)),
                Some(
                    "The harness reports 97% of its weekly usage limit used. It resets on Dec 1 · 18:00 UTC.",
                ),
            ),
            // The reset time has passed: the window has reset.
            (window(100., 300, Some(NOON - HOUR)), None, None),
            (
                window(100., 300, None),
                None,
                Some("The harness reports its 5-hour usage limit is used up."),
            ),
            // Claude Code reports a reached limit by its reset time alone.
            (
                Some(UsageWindow {
                    used_percent: None,
                    window_minutes: None,
                    reset_at_ms: Some(NOON + 2 * HOUR),
                }),
                None,
                Some("The harness reports its usage limit is used up. It resets at 14:00 UTC."),
            ),
            (
                Some(UsageWindow {
                    used_percent: Some(f64::NAN),
                    ..UsageWindow::default()
                }),
                None,
                None,
            ),
            (None, None, None),
        ] {
            let limits = UsageLimits { primary, secondary };
            assert_eq!(notice(&limits, NOON).as_deref(), expected);
        }
    }

    #[test]
    fn a_usage_limit_ending_names_the_reset_still_ahead() {
        let limits = UsageLimits {
            primary: Some(UsageWindow {
                used_percent: None,
                window_minutes: None,
                reset_at_ms: Some(NOON + 6 * HOUR),
            }),
            secondary: window(40., 10_080, Some(NOON + 30 * HOUR)),
        };
        assert_eq!(
            reset(&limits, NOON).as_deref(),
            Some("The harness says it resets at 18:00 UTC.")
        );
        assert_eq!(reset(&limits, NOON + 40 * HOUR), None);
    }
}
