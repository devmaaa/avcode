//! Searches loaded thread text and keeps a stable current match.
//!
//! A message counts what it draws, read once per part while a query is set
//! (`markdown::drawn`); the result is known by its item, its part and its
//! place among that part's occurrences, so moving to the next result reads
//! no text: the view finds it within one drawn part.

use std::collections::{BTreeSet, HashMap};

use crate::markdown::drawn::{self, Drawn};
use crate::thread::{Item, Thread};
use avcode_events::{EngineMessageSource, ToolCall, ToolCallContent};

/// History outside the window used to count Find matches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unsearched {
    Older,
    Newer,
    OlderAndNewer,
}

impl Unsearched {
    pub(crate) fn note(self) -> &'static str {
        match self {
            Self::Older => "Count covers the loaded part. Older history is outside this search.",
            Self::Newer => "Count covers the loaded part. Newer history is outside this search.",
            Self::OlderAndNewer => {
                "Count covers the loaded part. Older and newer history are outside this search."
            }
        }
    }
}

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
            None => vec![plain_matches(thread, index, query)],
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
fn plain_matches(thread: &Thread, index: usize, query: &str) -> usize {
    let item = &thread.items()[index];
    match item {
        Item::Tool(tool) if !thread.native.replaces_tool(index, item) => tool_matches(tool, query),
        Item::Engine {
            text,
            source: EngineMessageSource::DelegationResults { .. },
        } => {
            let shown = super::delegation::wake_text(text);
            matches(shown.as_deref().unwrap_or(text), query)
        }
        Item::Plan(steps) => steps.iter().map(|step| matches(&step.content, query)).sum(),
        Item::HistoryNotice(notice) => matches(&notice.text(), query),
        Item::WorkingFolderRebound(path) => {
            matches(&crate::permission::visible_controls(path), query)
        }
        Item::Engine { text, .. }
        | Item::Thought { text }
        | Item::WithdrawnMessage { text }
        | Item::QuestionNotice(text)
        | Item::EngineNotice(text)
        | Item::Subagent { title: text, .. } => matches(text, query),
        Item::TurnEnd {
            reason,
            detail,
            stop_origin,
            ..
        } => {
            let ending = super::turn::ending(*reason, detail.as_deref());
            let text = stop_origin
                .and_then(super::turn::stop_origin_label)
                .or(ending.detail);
            text.map_or(0, |text| matches(text, query))
        }
        _ => 0,
    }
}

fn matches(text: &str, query: &str) -> usize {
    text.to_lowercase().matches(query).count()
}

fn tool_matches(tool: &ToolCall, query: &str) -> usize {
    use crate::thread_markdown::{fence, raw_fields, raw_omission};
    use crate::tool_card::terminal;

    let progress = tool
        .progress
        .as_deref()
        .map_or(0, |text| matches(text, query));
    let locations: usize = tool
        .locations
        .iter()
        .filter(|location| {
            !tool.content.iter().any(|content| match content {
                ToolCallContent::Diff(diff) => diff.path == location.path,
                ToolCallContent::BinaryDiff { path, .. } => path == &location.path,
                _ => false,
            })
        })
        .map(|location| match location.line {
            Some(line) => matches(&format!("{}:{line}", location.path), query),
            None => matches(&location.path, query),
        })
        .sum();
    let exit = terminal::reported_exit(&tool.content);
    let details: usize = tool
        .content
        .iter()
        .enumerate()
        .map(|(index, content)| {
            tool_detail_matches(
                content,
                &tool.content[..index],
                exit.map(|(_, code)| code),
                query,
            )
        })
        .sum();
    let exit = exit.map_or(0, |(_, code)| matches(&terminal::exit_label(code), query));
    let raw: usize = raw_fields(tool)
        .into_iter()
        .map(|(label, text, omitted)| {
            let body = if let Some(text) = text {
                let mut source = String::new();
                fence(&mut source, "json", text);
                crate::markdown::shown::text(&source)
            } else if let Some(bytes) = omitted {
                raw_omission(bytes)
            } else {
                return 0;
            };
            matches(label, query) + matches(&body, query)
        })
        .sum();
    matches(&tool.title, query) + progress + locations + details + exit + raw
}

fn tool_detail_matches(
    content: &ToolCallContent,
    preceding: &[ToolCallContent],
    exit: Option<i64>,
    query: &str,
) -> usize {
    use crate::thread_markdown::{shortened, terminal_omission};

    match content {
        ToolCallContent::Text { text } => {
            if exit.is_some_and(|code| crate::tool_card::terminal::legacy_exit(text, code)) {
                return 0;
            }
            let mut drawn = Drawn::default();
            drawn.update(drawn::Source {
                text,
                opening: "",
                user: false,
                revision: 0,
            });
            drawn.counts(query).iter().sum()
        }
        ToolCallContent::Terminal { output, .. } => {
            matches(&crate::markdown::terminal::visible(output), query)
        }
        ToolCallContent::Diff(diff) => diff_matches(diff, query),
        ToolCallContent::BinaryDiff { path, .. } => path
            .rsplitn(2, '/')
            .map(|piece| matches(&crate::permission::visible_controls(piece), query))
            .sum(),
        ToolCallContent::Truncated {
            original_bytes,
            omitted_bytes,
        } => matches(
            &shortened(*original_bytes, *omitted_bytes, preceding),
            query,
        ),
        ToolCallContent::TerminalOmitted { omitted_bytes } => {
            matches(&terminal_omission(*omitted_bytes), query)
        }
        ToolCallContent::Unknown => matches("Unsupported tool output", query),
    }
}

fn diff_matches(diff: &avcode_events::Diff, query: &str) -> usize {
    use crate::diff::preview;

    let before = diff.old_text.as_deref();
    let preview = match &diff.unified_patch {
        Some(patch) => preview::supplied(&diff.path, patch),
        None => preview::prepare(&diff.path, before, &diff.new_text),
    };
    let mut count = matches(&crate::permission::visible_controls(&diff.path), query)
        + patch_matches(&preview.display_patch, query);
    if let Some(before) = before {
        // The card also offers bounded pages of omitted unchanged lines.
        for gap in preview.gaps {
            for page in 0..gap.pages() {
                if let Some((patch, _, _)) = gap.page(before, page) {
                    count += patch_matches(&patch, query);
                }
            }
        }
    }
    count
}

fn patch_matches(patch: &str, query: &str) -> usize {
    use gpui_kit::component::diff::DiffFile;

    if patch.is_empty() || DiffFile::parse(patch).is_err() {
        return 0;
    }
    let mut in_hunk = false;
    let mut count = 0;
    for line in patch.lines() {
        if line.starts_with("@@ ") {
            in_hunk = true;
        } else if line.starts_with("diff --git ") {
            in_hunk = false;
        } else if in_hunk && line.starts_with([' ', '+', '-']) {
            count += matches(&line[1..], query);
        }
    }
    count
}

#[cfg(test)]
mod tests;
