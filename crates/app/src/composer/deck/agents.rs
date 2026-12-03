//! The Agents trigger's compact and accessible wording.

/// The trigger's words: `Agents (3)`.
pub(crate) fn trigger(count: usize, waiting: usize, roomy: bool) -> String {
    let mut label = if roomy {
        format!("Agents ({count})")
    } else {
        count.to_string()
    };
    if waiting > 0 {
        label.push_str(&format!(" · {waiting} waiting"));
    }
    label
}

/// What the trigger says to assistive technology, waiting requests
/// included, so attention is never told by the dot alone.
pub(crate) fn trigger_spoken(count: usize, waiting: usize) -> String {
    let agents = if count == 1 {
        "1 delegated thread".to_owned()
    } else {
        format!("{count} delegated threads")
    };
    match waiting {
        0 => format!("Agents in this thread, {agents}"),
        1 => format!("Agents in this thread, {agents}, 1 needs you"),
        _ => format!("Agents in this thread, {agents}, {waiting} need you"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_trigger_counts_and_says_who_waits() {
        assert_eq!(trigger(3, 0, true), "Agents (3)");
        assert_eq!(trigger(3, 2, true), "Agents (3) · 2 waiting");
        assert_eq!(trigger(3, 2, false), "3 · 2 waiting");
        assert_eq!(
            trigger_spoken(1, 0),
            "Agents in this thread, 1 delegated thread"
        );
        assert_eq!(
            trigger_spoken(2, 1),
            "Agents in this thread, 2 delegated threads, 1 needs you"
        );
        assert_eq!(
            trigger_spoken(4, 2),
            "Agents in this thread, 4 delegated threads, 2 need you"
        );
    }
}
