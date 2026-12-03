//! Person-facing thread titles, folder names and relative times.

use std::path::Path;

use avcode_events::ThreadSummary;
use unicode_segmentation::UnicodeSegmentation as _;

/// A blank delegated thread's title, drawn in italics and muted.
pub(crate) const UNTITLED_AGENT: &str = "Untitled agent";

/// A delegated thread's title as every surface shows it (the sidebar, the
/// Recessed Well, the Agents shelf, the title row): the harness's words on
/// one line as plain text, runs of white space as one space and any other
/// control made visible, or `None` when nothing is left, for
/// [`UNTITLED_AGENT`].
pub(crate) fn agent_title(raw: &str) -> Option<String> {
    let line = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    (!line.is_empty()).then(|| crate::permission::visible_controls(&line).into_owned())
}

/// Whether `thread` is a delegated thread with a blank title.
pub(crate) fn untitled(thread: &ThreadSummary) -> bool {
    thread.delegated_harness.is_some() && agent_title(&thread.title).is_none()
}

pub(crate) fn title(thread: &ThreadSummary) -> String {
    if thread.delegated_harness.is_some() {
        return agent_title(&thread.title).unwrap_or_else(|| UNTITLED_AGENT.into());
    }
    let mut title = thread.title.trim().to_owned();
    if !thread.title_is_manual {
        if let Some(heading) = title.trim_start_matches('#').strip_prefix(' ') {
            title = heading.to_owned();
        }
        for marker in ["**", "__", "`"] {
            if title.matches(marker).count() >= 2 {
                title = title.replace(marker, "");
            }
        }
    }
    if title.is_empty() {
        "New thread".into()
    } else {
        title
    }
}

pub(super) fn folder_name(path: &str) -> &str {
    Path::new(path)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(path)
}

pub(super) fn folder_context(path: &str) -> String {
    let parent = Path::new(path)
        .parent()
        .and_then(Path::to_str)
        .unwrap_or(path);
    if parent.chars().take(81).count() <= 80 {
        return parent.to_owned();
    }
    let mut start = parent.len();
    let mut remaining = 79_usize;
    for (index, cluster) in parent.grapheme_indices(true).rev() {
        let Some(left) = remaining.checked_sub(cluster.chars().count()) else {
            break;
        };
        remaining = left;
        start = index;
    }
    format!("…{}", &parent[start..])
}

pub(crate) fn bounded(value: &str, limit: usize) -> String {
    if value.chars().take(limit + 1).count() <= limit {
        return value.to_owned();
    }
    let mut end = 0;
    let mut remaining = limit.saturating_sub(1);
    for cluster in value.graphemes(true) {
        let Some(left) = remaining.checked_sub(cluster.chars().count()) else {
            break;
        };
        remaining = left;
        end += cluster.len();
    }
    format!("{}…", &value[..end])
}

/// A count as the sidebar shows it, grouped by thousands: `1,284`.
pub(crate) fn count(value: usize) -> String {
    let digits = value.to_string();
    let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    grouped
}

/// When [`recency`]'s words for `then` change next, after `now`: the next
/// whole minute, hour, day, week or year since `then`. `None` without a
/// time.
pub(crate) fn recency_changes_at(then: u64, now: u64) -> Option<u64> {
    const MINUTE: u64 = 60_000;
    if then == 0 {
        return None;
    }
    let since = now.saturating_sub(then);
    // Each unit, and where the next larger one takes over.
    let (unit, until) = match since / MINUTE {
        0..60 => (MINUTE, 60 * MINUTE),
        60..1440 => (60 * MINUTE, 1440 * MINUTE),
        1440..10080 => (1440 * MINUTE, 10080 * MINUTE),
        10080..525600 => (10080 * MINUTE, 525600 * MINUTE),
        _ => (525600 * MINUTE, u64::MAX),
    };
    let next = ((since / unit + 1) * unit).min(until);
    Some(then.saturating_add(next).max(now + 1))
}

pub(crate) fn recency(then: u64, now: u64) -> String {
    if then == 0 {
        return String::new();
    }
    let minutes = now.saturating_sub(then) / 60_000;
    match minutes {
        0 => "now".into(),
        1..60 => format!("{minutes}m ago"),
        60..1440 => format!("{}h ago", minutes / 60),
        1440..10080 => format!("{}d ago", minutes / 1440),
        10080..525600 => format!("{}w ago", minutes / 10080),
        _ => format!("{}y ago", minutes / 525600),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_delegated_title_is_plain_text_on_one_line_or_untitled() {
        let cases = [
            ("Seam calibration", Some("Seam calibration")),
            ("  J ", Some("J")),
            ("   \n\t  ", None),
            ("", None),
            ("\u{3000}\u{a0}", None),
            ("Check\tthe\n\nlog", Some("Check the log")),
            ("<script>… **bold** &amp;", Some("<script>… **bold** &amp;")),
            ("a\u{202e}b", Some("a⟨U+202E⟩b")),
            ("ملف التفاصيل", Some("ملف التفاصيل")),
        ];
        for (raw, expected) in cases {
            assert_eq!(agent_title(raw).as_deref(), expected, "{raw:?}");
        }
    }

    #[test]
    fn every_title_of_a_delegated_thread_comes_from_one_function() {
        use avcode_events::{DriverSpec, Harness, ThreadInfo};
        let mut thread = ThreadSummary::new(
            ThreadInfo {
                id: avcode_events::ThreadId::new("c"),
                parent: Some(avcode_events::ThreadId::new("p")),
                driver: DriverSpec::Codex,
            },
            "   \n\t  ".into(),
            0,
        );
        // A thread the person started keeps its own fallback.
        assert_eq!(title(&thread), "New thread");
        assert!(!untitled(&thread));
        thread.delegated_harness = Some(Harness::Codex);
        assert_eq!(title(&thread), UNTITLED_AGENT);
        assert!(untitled(&thread));
        thread.title = "Check **001** in `a_file`".into();
        assert_eq!(title(&thread), "Check **001** in `a_file`");
        assert!(!untitled(&thread));
    }

    #[test]
    fn counts_are_grouped_by_thousands() {
        let cases = [
            (0, "0"),
            (7, "7"),
            (364, "364"),
            (999, "999"),
            (1_000, "1,000"),
            (1_284, "1,284"),
            (12_345, "12,345"),
            (1_234_567, "1,234,567"),
        ];
        for (value, shown) in cases {
            assert_eq!(count(value), shown);
        }
    }

    #[test]
    fn the_words_change_exactly_when_recency_says_something_else() {
        let then = 80_000_000_000;
        for since in [
            0,
            1,
            59_999,
            60_000,
            61_234,
            3_599_999,
            3_600_000,
            7_300_000,
            86_399_999,
            86_400_000,
            604_799_999,
            604_800_000,
            31_535_999_999,
            31_536_000_000,
        ] {
            let now = then + since;
            let at = recency_changes_at(then, now).unwrap_or(u64::MAX);
            assert!(at > now, "{since}");
            assert_eq!(recency(then, at - 1), recency(then, now), "{since}");
            assert_ne!(recency(then, at), recency(then, now), "{since}");
        }
        assert_eq!(recency_changes_at(0, then), None);
        // A time ahead of the clock reads "now" until a minute past it.
        assert_eq!(recency_changes_at(then + 5_000, then), Some(then + 65_000));
    }

    #[test]
    fn recency_handles_missing_and_future_times_and_uses_larger_units() {
        let now = 80_000_000_000;
        assert_eq!(recency(0, now), "");
        assert_eq!(recency(now + 4, now), "now");
        assert_eq!(recency(now - 59_999, now), "now");
        assert_eq!(recency(now - 60_000, now), "1m ago");
        assert_eq!(recency(now - 3_600_000, now), "1h ago");
        assert_eq!(recency(now - 86_400_000, now), "1d ago");
        assert_eq!(recency(now - 604_800_000, now), "1w ago");
        assert_eq!(recency(now - 31_536_000_000, now), "1y ago");
    }
}

#[cfg(test)]
mod grapheme_tests {
    use super::*;

    #[test]
    fn ellipsis_keeps_only_whole_graphemes_at_the_scalar_budget() {
        for cluster in ["e\u{301}", "👩‍💻", "🇦🇲"] {
            let prefix = "x".repeat(78);
            let source = format!("{prefix}{cluster} tail");
            assert_eq!(bounded(&source, 80), format!("{prefix}…"));
            assert_eq!(bounded(cluster, 80), cluster);
        }
        assert_eq!(bounded("ملف", 80), "ملف");
        assert_eq!(bounded(&"x".repeat(900), 80).chars().count(), 80);
        let parent = format!("/archive/{}/تفاصيل", "x".repeat(100));
        let path = format!("{parent}/review");
        assert!(folder_context(&path).starts_with('…'));
        assert!(folder_context(&path).ends_with("/تفاصيل"));
    }
}
