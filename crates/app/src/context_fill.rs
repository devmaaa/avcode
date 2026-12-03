//! How full a thread's context window is, from the latest `Usage` the harness
//! reported, in words short enough for the title row.

use avcode_events::Usage;

/// From this share on, the label says the context is nearly full.
const NEARLY_FULL_PERCENT: u64 = 85;

/// The label for the title row, or `None` when the harness reported nothing
/// about the context window.
pub(crate) fn label(usage: &Usage) -> Option<String> {
    let used = usage.context_used?;
    match usage.context_size.filter(|&size| size > 0) {
        Some(size) if used >= size => Some("Context full".into()),
        Some(size) => {
            let percent = used.saturating_mul(100) / size;
            Some(if percent >= NEARLY_FULL_PERCENT {
                format!("Context {percent}% full")
            } else {
                format!("{percent}% of context used")
            })
        }
        None => Some(format!("{} context tokens", tokens(used))),
    }
}

/// The row's meta: the model answering and, when known, how full its
/// context is.
pub(crate) fn meta(model: &str, usage: Option<&Usage>) -> String {
    match usage.and_then(label) {
        Some(fill) => format!("{model} · {fill}"),
        None => model.to_owned(),
    }
}

fn tokens(count: u64) -> String {
    match count {
        0..1_000 => count.to_string(),
        1_000..1_000_000 => format!("{}k", count / 1_000),
        _ => format!("{}.{}M", count / 1_000_000, count % 1_000_000 / 100_000),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usage(used: Option<u64>, size: Option<u64>) -> Usage {
        Usage {
            context_used: used,
            context_size: size,
            ..Usage::default()
        }
    }

    #[test]
    fn the_context_fill_reads_as_a_share_or_a_count() {
        for (used, size, expected) in [
            (Some(50_000), Some(200_000), Some("25% of context used")),
            (Some(172_000), Some(200_000), Some("Context 86% full")),
            (Some(200_000), Some(200_000), Some("Context full")),
            (Some(250_000), Some(200_000), Some("Context full")),
            (Some(0), Some(200_000), Some("0% of context used")),
            (Some(42_500), None, Some("42k context tokens")),
            (Some(1_250_000), Some(0), Some("1.2M context tokens")),
            (Some(512), None, Some("512 context tokens")),
            (None, Some(200_000), None),
            (None, None, None),
        ] {
            assert_eq!(label(&usage(used, size)).as_deref(), expected);
        }
    }

    #[test]
    fn the_meta_joins_the_model_and_the_fill() {
        let half = usage(Some(100), Some(200));
        let size_only = usage(None, Some(200));
        for (usage, expected) in [
            (Some(&half), "Sonnet · 50% of context used"),
            (Some(&size_only), "Sonnet"),
            (None, "Sonnet"),
        ] {
            assert_eq!(meta("Sonnet", usage), expected);
        }
    }
}
