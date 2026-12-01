//! Person-facing thread titles, folder names and relative times.

use std::path::Path;

use avcode_events::ThreadSummary;
use unicode_segmentation::UnicodeSegmentation as _;

pub(crate) fn title(thread: &ThreadSummary) -> String {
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
