//! Searches loaded thread text and keeps a stable current match.

use std::collections::BTreeSet;

use crate::thread::Item;
use avcode_events::ToolCallContent;

#[derive(Default)]
pub(crate) struct Search {
    pub(crate) open: bool,
    query: String,
    matches: Vec<(usize, usize)>,
    at: usize,
    streamed: BTreeSet<usize>,
}

impl Search {
    pub(crate) fn query(&self) -> &str {
        &self.query
    }

    pub(crate) fn set_query(&mut self, query: String, items: &[Item]) -> bool {
        if self.query == query {
            return false;
        }
        self.query = query;
        self.reindex(items, |_| None);
        true
    }

    pub(crate) fn reindex(&mut self, items: &[Item], map: impl FnOnce(usize) -> Option<usize>) {
        let current = self
            .matches
            .get(self.at)
            .and_then(|&(item, ordinal)| Some((map(item)?, ordinal)));
        self.matches.clear();
        self.streamed.clear();
        let query = self.query.trim().to_lowercase();
        for (index, item) in items.iter().enumerate() {
            self.matches.extend(matches(index, item, &query));
        }
        self.at = current
            .and_then(|key| self.matches.binary_search(&key).ok())
            .unwrap_or_else(|| self.matches.len().saturating_sub(1));
    }

    pub(crate) fn update_item(&mut self, index: usize, item: &Item) {
        if self.query.trim().is_empty() {
            return;
        }
        let current = self.matches.get(self.at).copied();
        let from = self.matches.partition_point(|&(item, _)| item < index);
        let through = self.matches.partition_point(|&(item, _)| item <= index);
        self.matches.splice(
            from..through,
            matches(index, item, &self.query.trim().to_lowercase()),
        );
        self.at = current
            .and_then(|key| self.matches.binary_search(&key).ok())
            .unwrap_or_else(|| self.at.min(self.matches.len().saturating_sub(1)));
    }

    pub(crate) fn defer_streamed(&mut self, index: usize) {
        if !self.query.trim().is_empty() {
            self.streamed.insert(index);
        }
    }

    pub(crate) fn flush_streamed(&mut self, items: &[Item]) {
        for index in std::mem::take(&mut self.streamed) {
            if let Some(item) = items.get(index) {
                self.update_item(index, item);
            }
        }
    }

    pub(crate) fn step(&mut self, back: bool) {
        let count = self.matches.len();
        if count != 0 {
            self.at = if back {
                (self.at + count - 1) % count
            } else {
                (self.at + 1) % count
            };
        }
    }

    pub(crate) fn current_item(&self) -> Option<usize> {
        self.open
            .then(|| self.matches.get(self.at).map(|hit| hit.0))
            .flatten()
    }

    pub(crate) fn current_occurrence(&self) -> Option<(usize, usize, String)> {
        let item = self.current_item()?;
        let &(_, occurrence) = self.matches.get(self.at)?;
        Some((item, occurrence, self.query.trim().to_lowercase()))
    }

    pub(crate) fn count(&self) -> String {
        match self.matches.len() {
            _ if self.query.trim().is_empty() => String::new(),
            0 => "No matches".into(),
            count => format!("{} of {count}", self.at + 1),
        }
    }
}

fn matches(index: usize, item: &Item, query: &str) -> Vec<(usize, usize)> {
    if query.is_empty() {
        return Vec::new();
    }
    let text: Vec<&str> = match item {
        Item::User { text }
        | Item::Engine { text, .. }
        | Item::Thought { text }
        | Item::Message { text } => vec![text],
        Item::Tool(tool) => {
            let mut parts = vec![tool.title.as_str()];
            parts.extend(tool.locations.iter().map(|location| location.path.as_str()));
            parts.extend(tool.content.iter().filter_map(|content| match content {
                ToolCallContent::Text { text } => Some(text.as_str()),
                ToolCallContent::Diff(diff) => Some(diff.new_text.as_str()),
                ToolCallContent::Terminal { output, .. } => Some(output.as_str()),
                _ => None,
            }));
            parts
        }
        Item::Plan(steps) => steps.iter().map(|step| step.content.as_str()).collect(),
        Item::Subagent { title, .. } => vec![title],
        Item::TurnEnd {
            detail: Some(text), ..
        } => vec![text],
        _ => return Vec::new(),
    };
    let total: usize = text
        .iter()
        .map(|text| text.to_lowercase().match_indices(query).count())
        .sum();
    (0..total).map(|ordinal| (index, ordinal)).collect()
}

/// Match a case-folded occurrence and return boundaries in the original UTF-8.
pub(crate) fn occurrence(
    text: &str,
    query: &str,
    ordinal: usize,
) -> Option<std::ops::Range<usize>> {
    let folded = text.to_lowercase();
    let (start, matching) = folded.match_indices(query).nth(ordinal)?;
    let end = start + matching.len();
    if text.is_ascii() {
        return Some(start..end);
    }
    let mut folded_offset = 0;
    let mut source_start = None;
    for (index, character) in text.char_indices() {
        folded_offset += character.to_lowercase().map(char::len_utf8).sum::<usize>();
        if folded_offset > start && source_start.is_none() {
            source_start = Some(index);
        }
        if folded_offset >= end {
            return Some(source_start?..index + character.len_utf8());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_batches_streamed_chunks_and_finds_a_match_across_chunk_boundaries() {
        let mut search = Search::default();
        search.set_query("replayed".into(), &[Item::Message { text: "Log".into() }]);
        for _ in 0..20 {
            search.defer_streamed(0);
        }
        assert_eq!(search.streamed.len(), 1);
        assert_eq!(search.count(), "No matches");
        search.flush_streamed(&[Item::Message {
            text: "Log replayed".into(),
        }]);
        assert_eq!(search.count(), "1 of 1");
        assert!(search.streamed.is_empty());
    }

    #[test]
    fn stepping_wraps_and_updates_only_the_changed_message() {
        let user = Item::User {
            text: "Replay replay".into(),
        };
        let reply = Item::Message {
            text: "Replayer".into(),
        };
        let mut find = Search {
            open: true,
            ..Search::default()
        };
        find.set_query(" replay ".into(), &[user, reply]);
        assert_eq!(find.count(), "3 of 3");
        assert_eq!(find.current_item(), Some(1));
        find.step(false);
        assert_eq!(find.current_item(), Some(0));
        find.step(true);
        find.update_item(
            1,
            &Item::Message {
                text: "none".into(),
            },
        );
        assert_eq!(find.count(), "2 of 2");
    }
    #[test]
    fn case_folding_returns_source_boundaries() {
        assert_eq!(occurrence("a İ next", "next", 0), Some(5..9));
        assert_eq!(occurrence("RePlay replay", "replay", 1), Some(7..13));
    }
}
