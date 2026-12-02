//! Searches loaded thread text and keeps a stable current match.
//!
//! A message counts what it draws, read once per part while a query is set
//! (`markdown::drawn`); the result is known by its item, its part and its
//! place among that part's occurrences, so moving to the next result reads
//! no text: the view finds it within one drawn part.

use std::collections::{BTreeSet, HashMap};

use crate::markdown::drawn::{self, Drawn};
use crate::thread::{Item, Thread};
use avcode_events::ToolCallContent;

#[derive(Default)]
pub(crate) struct Search {
    pub(crate) open: bool,
    query: String,
    /// The items with matches, in order: one entry per item, however many
    /// times it matches.
    rows: Vec<Row>,
    /// How many matches come before each row.
    firsts: Vec<usize>,
    total: usize,
    /// The current match among all of them.
    at: usize,
    streamed: BTreeSet<usize>,
    /// What each message draws, kept while a query is set.
    drawn: HashMap<usize, Drawn>,
    /// How many times one item was counted again, for the tests that keep
    /// a batch to one count per changed row.
    #[cfg(test)]
    pub(crate) updates: usize,
}

struct Row {
    item: usize,
    count: usize,
    /// The matches in each part a long message is drawn in.
    parts: Vec<usize>,
}

/// The current result: the item, the part of it that is drawn, and the
/// result's place among the occurrences of the folded query there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Occurrence {
    pub(crate) item: usize,
    pub(crate) part: usize,
    pub(crate) ordinal: usize,
    pub(crate) query: String,
}

impl Search {
    pub(crate) fn query(&self) -> &str {
        &self.query
    }

    fn folded(&self) -> String {
        self.query.trim().to_lowercase()
    }

    pub(crate) fn set_query(&mut self, query: String, thread: &Thread) -> bool {
        if self.query == query {
            return false;
        }
        self.query = query;
        if self.folded().is_empty() {
            self.drawn.clear();
        }
        // The items stayed where they were: what they draw is kept.
        self.recount(thread, None);
        true
    }

    /// Counts every item again. `map` takes an item's old index to its new
    /// one when items moved (older history arrived); what an item draws is
    /// kept under its new index.
    pub(crate) fn reindex(&mut self, thread: &Thread, map: impl Fn(usize) -> Option<usize>) {
        let current = self
            .key(self.at)
            .and_then(|(item, ordinal)| Some((map(item)?, ordinal)));
        let moved = std::mem::take(&mut self.drawn);
        self.drawn = moved
            .into_iter()
            .filter_map(|(item, drawn)| Some((map(item)?, drawn)))
            .collect();
        self.recount(thread, current);
    }

    /// Counts every item, keeping the result `current` (item, ordinal) when
    /// it still exists, else moving to the last one.
    fn recount(&mut self, thread: &Thread, current: Option<(usize, usize)>) {
        self.streamed.clear();
        let query = self.folded();
        self.rows = (0..thread.items().len())
            .filter_map(|index| self.row_for(thread, index, &query))
            .collect();
        self.count_rows();
        self.at = current
            .and_then(|key| self.position(key))
            .unwrap_or_else(|| self.total.saturating_sub(1));
    }

    pub(crate) fn update_item(&mut self, index: usize, thread: &Thread) {
        let query = self.folded();
        if query.is_empty() {
            return;
        }
        #[cfg(test)]
        {
            self.updates += 1;
        }
        let current = self.key(self.at);
        let row = self.row_for(thread, index, &query);
        match (self.rows.binary_search_by_key(&index, |row| row.item), row) {
            (Ok(at), None) => {
                self.rows.remove(at);
            }
            (Ok(at), Some(row)) => self.rows[at] = row,
            (Err(_), None) => {}
            (Err(at), Some(row)) => self.rows.insert(at, row),
        }
        self.count_rows();
        self.at = current
            .and_then(|key| self.position(key))
            .unwrap_or_else(|| self.at.min(self.total.saturating_sub(1)));
    }

    /// Item `index`'s row, when it matches.
    fn row_for(&mut self, thread: &Thread, index: usize, query: &str) -> Option<Row> {
        if query.is_empty() {
            return None;
        }
        let parts = match drawn_source(thread, index) {
            Some(source) => {
                let drawn = self.drawn.entry(index).or_default();
                drawn.update(source);
                drawn.counts(query).to_vec()
            }
            None => vec![plain_matches(&thread.items()[index], query)],
        };
        let count = parts.iter().sum();
        (count > 0).then_some(Row {
            item: index,
            count,
            parts,
        })
    }

    fn count_rows(&mut self) {
        self.firsts.clear();
        self.total = 0;
        for row in &self.rows {
            self.firsts.push(self.total);
            self.total += row.count;
        }
    }

    /// Match `at` as (item, ordinal within the item).
    fn key(&self, at: usize) -> Option<(usize, usize)> {
        let (row, ordinal) = self.row_of(at)?;
        Some((self.rows[row].item, ordinal))
    }

    fn row_of(&self, at: usize) -> Option<(usize, usize)> {
        if at >= self.total {
            return None;
        }
        let row = self
            .firsts
            .partition_point(|&first| first <= at)
            .checked_sub(1)?;
        Some((row, at - self.firsts[row]))
    }

    fn position(&self, (item, ordinal): (usize, usize)) -> Option<usize> {
        let row = self.rows.binary_search_by_key(&item, |row| row.item).ok()?;
        (ordinal < self.rows[row].count).then(|| self.firsts[row] + ordinal)
    }

    pub(crate) fn defer_streamed(&mut self, index: usize) {
        if !self.query.trim().is_empty() {
            self.streamed.insert(index);
        }
    }

    pub(crate) fn flush_streamed(&mut self, thread: &Thread) {
        for index in std::mem::take(&mut self.streamed) {
            if index < thread.items().len() {
                self.update_item(index, thread);
            }
        }
    }

    pub(crate) fn step(&mut self, back: bool) {
        let count = self.total;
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
            .then(|| self.key(self.at).map(|(item, _)| item))
            .flatten()
    }

    /// The current result, found from the counts kept per part.
    pub(crate) fn current_occurrence(&self) -> Option<Occurrence> {
        if !self.open {
            return None;
        }
        let (row, mut ordinal) = self.row_of(self.at)?;
        let row = &self.rows[row];
        let mut part = 0;
        for &count in &row.parts {
            if ordinal < count {
                break;
            }
            ordinal -= count;
            part += 1;
        }
        Some(Occurrence {
            item: row.item,
            part,
            ordinal,
            query: self.folded(),
        })
    }

    pub(crate) fn count(&self) -> String {
        match self.total {
            _ if self.query.trim().is_empty() => String::new(),
            0 => "No matches".into(),
            count => format!("{} of {count}", self.at + 1),
        }
    }

    /// Bytes of drawn text read for counting, for the tests.
    #[cfg(test)]
    fn read(&self) -> usize {
        self.drawn.values().map(|drawn| drawn.read).sum()
    }
}

/// How item `index` is drawn as Markdown, as its row draws it.
fn drawn_source(thread: &Thread, index: usize) -> Option<drawn::Source<'_>> {
    let revision = thread.text_revision(index);
    let (text, opening, user) = match thread.items().get(index)? {
        Item::User { text } => (text.as_str(), "", true),
        Item::Message { text } => {
            let (opening, text) = thread.answers.display_parts(index, text);
            (text, opening, false)
        }
        Item::Engine { text, .. } | Item::Thought { text } => (text.as_str(), "", false),
        _ => return None,
    };
    Some(drawn::Source {
        text,
        opening,
        user,
        revision,
    })
}

/// How many times an item not drawn as Markdown matches.
fn plain_matches(item: &Item, query: &str) -> usize {
    let text: Vec<&str> = match item {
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
        _ => return 0,
    };
    text.iter()
        .map(|text| text.to_lowercase().matches(query).count())
        .sum()
}

#[cfg(test)]
mod tests;
