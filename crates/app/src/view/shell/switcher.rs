//! Query matching and ranking for the thread switcher.

use std::cmp::Reverse;
use std::collections::HashMap;

use avcode_events::{ThreadId, ThreadSummary};

use super::history::History;
use crate::{discovery, thread_index};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Target {
    Thread(ThreadId),
    Command(Command),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Command {
    New,
    Sidebar,
    Attention,
    NextAttention,
    Archived,
    Back,
    Forward,
}

const COMMANDS: [Command; 7] = [
    Command::New,
    Command::Attention,
    Command::NextAttention,
    Command::Archived,
    Command::Sidebar,
    Command::Back,
    Command::Forward,
];

impl Command {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::New => "New thread",
            Self::Sidebar => "Toggle sidebar",
            Self::Attention => "Show Needs you",
            Self::NextAttention => "Open next thread that needs you",
            Self::Archived => "Show archived threads",
            Self::Back => "Go back",
            Self::Forward => "Go forward",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Scope {
    Threads,
    Archive,
}

impl Scope {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Threads => "Threads",
            Self::Archive => "Archive",
        }
    }

    pub(super) fn other(self) -> Self {
        match self {
            Self::Threads => Self::Archive,
            Self::Archive => Self::Threads,
        }
    }
}

pub(super) struct ResultRow {
    pub(super) target: Target,
    pub(super) title: String,
    pub(super) detail: String,
}

pub(super) fn search(
    threads: &thread_index::Summaries,
    history: &History,
    query: &str,
    scope: Scope,
) -> Vec<ResultRow> {
    let query = query.trim().to_lowercase();
    let words: Vec<_> = query.split_whitespace().collect();
    let mut recent = HashMap::new();
    for (position, id) in history.recent().enumerate() {
        recent.entry(id).or_insert(position);
    }
    let mut results: Vec<_> = threads
        .values()
        .filter(|thread| thread.archived == (scope == Scope::Archive))
        .filter_map(|thread| {
            let rank = if words.is_empty() {
                0
            } else {
                rank(
                    &thread_index::title(thread),
                    &thread_detail(thread),
                    &query,
                    &words,
                )?
            };
            Some((
                (
                    rank,
                    recent.get(&thread.info.id).copied().unwrap_or(usize::MAX),
                    thread_index::activity_key(thread),
                    Some(&thread.info.id),
                ),
                Candidate::Thread(thread),
            ))
        })
        .collect();
    if words.is_empty() {
        results.sort_by_key(|(key, _)| *key);
        return results
            .into_iter()
            .take(8)
            .map(|(_, candidate)| candidate.row())
            .chain(COMMANDS.map(|command| Candidate::Command(command).row()))
            .collect();
    }
    results.extend(COMMANDS.into_iter().filter_map(|command| {
        let rank = rank(command.label(), "Command", &query, &words)?;
        Some((
            (rank, usize::MAX, (Reverse(0), Reverse(0)), None),
            Candidate::Command(command),
        ))
    }));
    results.sort_by_key(|(key, _)| *key);
    results
        .into_iter()
        .take(40)
        .map(|(_, candidate)| candidate.row())
        .collect()
}

enum Candidate<'a> {
    Thread(&'a ThreadSummary),
    Command(Command),
}

impl Candidate<'_> {
    fn row(self) -> ResultRow {
        match self {
            Self::Thread(thread) => thread_result(thread),
            Self::Command(command) => ResultRow {
                target: Target::Command(command),
                title: command.label().into(),
                detail: "Command".into(),
            },
        }
    }
}

fn thread_result(thread: &ThreadSummary) -> ResultRow {
    ResultRow {
        target: Target::Thread(thread.info.id.clone()),
        title: thread_index::title(thread),
        detail: if thread.archived {
            format!("Archived · {}", thread_detail(thread))
        } else {
            thread_detail(thread)
        },
    }
}

fn thread_detail(thread: &ThreadSummary) -> String {
    let harness = discovery::label(&thread.info.driver);
    thread
        .working_directory
        .as_deref()
        .map_or_else(|| harness.into(), |folder| format!("{harness} · {folder}"))
}

fn rank(title: &str, detail: &str, query: &str, words: &[&str]) -> Option<u8> {
    let title = title.to_lowercase();
    let detail = detail.to_lowercase();
    if !words
        .iter()
        .all(|word| title.contains(word) || detail.contains(word))
    {
        return None;
    }
    Some(if title == query {
        0
    } else if title.starts_with(query) {
        1
    } else if words.iter().all(|word| title.contains(word)) {
        2
    } else {
        3
    })
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use avcode_events::{DriverSpec, ThreadInfo};

    use super::*;

    #[test]
    fn words_can_match_different_fields_and_title_matches_rank_higher() {
        let make = |id, title: &str, folder: &str| {
            let id = ThreadId::new(id);
            let mut thread = ThreadSummary::new(
                ThreadInfo {
                    id: id.clone(),
                    parent: None,
                    driver: DriverSpec::Codex,
                },
                title.into(),
                1,
            );
            thread.working_directory = Some(folder.into());
            thread.archived = id.0 == "archived";
            (id, Rc::new(thread))
        };
        let threads = [
            make("a", "Review release", "/code/field-notes"),
            make("b", "Field notes", "/code"),
            make("archived", "Past release", "/code/past-project"),
        ]
        .into_iter()
        .collect();
        let mut history = History::default();
        history.visit(&ThreadId::new("a"));
        assert_eq!(
            search(&threads, &history, "", Scope::Threads)[0].title,
            "Review release"
        );
        assert_eq!(
            search(&threads, &history, "FIELD", Scope::Threads)[0].title,
            "Field notes"
        );
        assert_eq!(
            search(&threads, &history, "codex release", Scope::Threads)[0].title,
            "Review release"
        );
        assert_eq!(
            search(&threads, &history, "archived", Scope::Threads)[0].target,
            Target::Command(Command::Archived)
        );
        assert!(search(&threads, &history, "missing word", Scope::Threads).is_empty());
        for query in ["past-project", "Past release"] {
            assert!(search(&threads, &history, query, Scope::Threads).is_empty());
            let archived = search(&threads, &history, query, Scope::Archive);
            assert_eq!(archived[0].title, "Past release");
            assert!(archived[0].detail.starts_with("Archived · "));
        }
    }
}
