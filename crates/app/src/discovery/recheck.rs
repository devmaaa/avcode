use std::time::{Duration, Instant};

const AUTOMATIC_REFRESH_INTERVAL: Duration = Duration::from_secs(60);

/// Event-driven requests. An idle window schedules no discovery work.
#[derive(Default)]
pub(crate) struct Recheck {
    last: Option<Instant>,
    copied: bool,
    finished: bool,
}

impl Recheck {
    pub(crate) fn first_check(&self, discovery: &super::Discovery) -> bool {
        !self.finished && matches!(discovery, super::Discovery::Checking)
    }

    pub(crate) fn finished(&mut self) {
        self.finished = true;
    }

    pub(crate) fn copied_command(&mut self) {
        self.copied = true;
    }

    pub(crate) fn after_focus(&self, active: bool, now: Instant) -> bool {
        active && self.copied && self.automatic_due(now)
    }

    pub(crate) fn automatic_due(&self, now: Instant) -> bool {
        self.last
            .is_none_or(|then| now.saturating_duration_since(then) >= AUTOMATIC_REFRESH_INTERVAL)
    }

    #[cfg(feature = "snapshots")]
    pub(crate) fn last_request(&self) -> Option<Instant> {
        self.last
    }

    pub(crate) fn started(&mut self, now: Instant) {
        self.last = Some(now);
    }

    pub(crate) fn returned_after_copy(&mut self) {
        self.copied = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_setup_copy_arms_only_a_return_to_the_window_and_respects_the_interval() {
        let mut recheck = Recheck::default();
        let now = Instant::now();
        recheck.started(now);
        let later = now + AUTOMATIC_REFRESH_INTERVAL;
        assert!(!recheck.after_focus(true, later));
        recheck.copied_command();
        assert!(!recheck.after_focus(false, later));
        assert!(!recheck.after_focus(true, later - Duration::from_millis(1)));
        assert!(recheck.after_focus(true, later));
        recheck.started(later);
        assert!(recheck.after_focus(true, later + AUTOMATIC_REFRESH_INTERVAL));
        recheck.returned_after_copy();
        assert!(!recheck.after_focus(true, later + AUTOMATIC_REFRESH_INTERVAL));
    }
}
