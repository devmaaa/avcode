//! Which end of the log is beyond the history window Find searched.

use crate::conversation::search::Unsearched;

use super::History;

impl History {
    pub(crate) fn unsearched(&self) -> Option<Unsearched> {
        let newer = self.has_newer() || !self.is_current(self.archive.last());
        match (self.has_older(), newer) {
            (true, true) => Some(Unsearched::OlderAndNewer),
            (true, false) => Some(Unsearched::Older),
            (false, true) => Some(Unsearched::Newer),
            (false, false) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use avcode_events::Seq;

    use super::*;

    #[test]
    fn find_names_the_ends_outside_its_window() {
        let mut history = History::default();
        assert_eq!(history.unsearched(), None);
        history.older = Some(Seq(2));
        assert_eq!(history.unsearched(), Some(Unsearched::Older));
        history.observed = Some(Seq(5));
        assert_eq!(history.unsearched(), Some(Unsearched::OlderAndNewer));
        history.older = None;
        assert_eq!(history.unsearched(), Some(Unsearched::Newer));
        history.observed = None;
        assert_eq!(history.unsearched(), None);
    }
}
