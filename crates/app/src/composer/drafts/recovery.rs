//! Drafts kept for explicit recovery after reopening unreadable storage.

use std::io;
use std::ops::Bound::{Excluded, Included, Unbounded};

use super::{DraftFile, Drafts, first, legacy, writer::Changes};

const PREFIX: &str = "\0recovery:";

#[derive(Clone, Copy)]
pub(crate) enum Source<'a> {
    OlderDraftFile,
    Thread(&'a str),
    NewThread { folder: &'a str, parent: &'a str },
}

pub(crate) struct Recovery<'a> {
    pub(crate) key: &'a str,
    pub(crate) source: Source<'a>,
    pub(crate) text: &'a str,
    pub(super) settings: Option<first::Settings>,
}

/// Save the new drafts and their unseen predecessors in one transaction.
pub(super) fn protect_unseen(drafts: &Drafts, pending: &Changes) -> io::Result<Changes> {
    let mut writes = pending.clone();
    let mut serial = last_serial(drafts);
    for (key, latest) in pending {
        if let Some(earlier) = drafts.get(key)
            && !earlier.is_empty()
            && earlier != latest
        {
            serial = serial
                .checked_add(1)
                .ok_or_else(|| io::Error::other("draft recovery IDs are exhausted"))?;
            writes.insert(format!("{PREFIX}{serial:020}:{key}"), earlier.clone());
        }
    }
    Ok(writes)
}

/// The highest recovery serial in use.
fn last_serial(drafts: &Drafts) -> u64 {
    rows(drafts)
        .filter_map(|(key, _)| {
            key.strip_prefix(PREFIX)?
                .split_once(':')?
                .0
                .parse::<u64>()
                .ok()
        })
        .max()
        .unwrap_or_default()
}

pub(super) fn source_key(key: &str) -> Option<&str> {
    let (_, source) = key.strip_prefix(PREFIX)?.split_once(':')?;
    Some(source)
}

pub(super) fn rows(drafts: &Drafts) -> impl Iterator<Item = (&String, &gpui_kit::SharedString)> {
    drafts
        .range::<str, _>((Included(PREFIX), Unbounded))
        .take_while(|(key, _)| key.starts_with(PREFIX))
}

impl DraftFile {
    /// Moves a thread's draft into the recovery slot, with the thread as
    /// its source, instead of erasing it.
    pub(crate) fn keep_for_recovery(&mut self, thread: &avcode_events::ThreadId) {
        let text = self.read(&thread.0);
        if text.is_empty() {
            return;
        }
        let Some(serial) = last_serial(&self.drafts).checked_add(1) else {
            log::warn!("draft recovery IDs are exhausted; the draft is kept in place");
            return;
        };
        let kept = format!("{PREFIX}{serial:020}:{}", thread.0);
        let text: gpui_kit::SharedString = text.to_owned().into();
        self.write([(kept, text), (thread.0.clone(), "".into())]);
    }

    pub(crate) fn next_recovery(&self, after: Option<&str>) -> Option<Recovery<'_>> {
        if after.is_none()
            && let Some(legacy) = self.recovery(legacy::FIRST_MESSAGE)
        {
            return Some(legacy);
        }
        let start = after
            .filter(|key| key.starts_with(PREFIX))
            .map_or(Included(PREFIX), Excluded);
        self.drafts
            .range::<str, _>((start, Unbounded))
            .take_while(|(key, _)| key.starts_with(PREFIX))
            .find_map(|(key, value)| decode(key, value))
    }

    pub(crate) fn recovery(&self, key: &str) -> Option<Recovery<'_>> {
        let (key, value) = self.drafts.get_key_value(key)?;
        decode(key, value)
    }
}

fn decode<'a>(key: &'a str, row: &'a str) -> Option<Recovery<'a>> {
    if row.is_empty() {
        return None;
    }
    if key == legacy::FIRST_MESSAGE {
        return Some(Recovery {
            key,
            source: Source::OlderDraftFile,
            text: row,
            settings: None,
        });
    }
    let source = source_key(key)?;
    if let Some((folder, parent)) = first::Place::split(source) {
        let draft = first::decode(row)?;
        if matches!(draft.start, first::Start::Starting(_)) {
            return None;
        }
        Some(Recovery {
            key,
            source: Source::NewThread { folder, parent },
            text: draft.text,
            settings: Some(draft.settings),
        })
    } else {
        Some(Recovery {
            key,
            source: Source::Thread(source),
            text: row,
            settings: None,
        })
    }
}
