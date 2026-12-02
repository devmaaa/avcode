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

/// A recovery file's rows as new recovery rows naming their source. They
/// are never compared with or written over a live draft: the file may come
/// from another store, and its text is still the person's.
pub(super) fn keep_unsaved(
    drafts: &Drafts,
    unsaved: &std::collections::BTreeMap<String, String>,
) -> io::Result<Changes> {
    let mut serial = last_serial(drafts);
    let mut writes = Changes::new();
    for (key, text) in unsaved {
        if text.is_empty() {
            continue;
        }
        // A setting left unsaved keeps its own row, told once in Settings.
        if key.starts_with(super::unsaved::SETTING) {
            writes.insert(key.clone(), text.clone().into());
            continue;
        }
        // A recovery row keeps its own source.
        let source = recovery_source(key).unwrap_or(key);
        serial = serial
            .checked_add(1)
            .ok_or_else(|| io::Error::other("draft recovery IDs are exhausted"))?;
        writes.insert(
            format!("{PREFIX}{serial:020}:{source}"),
            text.clone().into(),
        );
    }
    Ok(writes)
}

fn recovery_source(key: &str) -> Option<&str> {
    key.starts_with(PREFIX).then(|| source_key(key)).flatten()
}

/// A row that belongs to no thread that exists, or whose kind is unknown.
fn orphan(key: &str, exists: &impl Fn(&avcode_events::ThreadId) -> bool) -> bool {
    if key.starts_with(PREFIX)
        || key.starts_with(super::unsaved::IMPORTED)
        || key.starts_with(super::unsaved::SETTING)
        || key == legacy::FIRST_MESSAGE
        || first::Place::split(key).is_some()
    {
        return false;
    }
    key.starts_with('\0') || !exists(&avcode_events::ThreadId::new(key))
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
        self.keep_row(&thread.0);
    }

    /// Reconciles draft rows with the threads that exist: a thread's draft
    /// whose thread is gone (deleted while avcode could not apply it, or
    /// lost from a list), and a row whose meaning avcode does not know,
    /// move to the recovery slot. Nothing is deleted or left invisible.
    pub(crate) fn reconcile_threads(&mut self, exists: impl Fn(&avcode_events::ThreadId) -> bool) {
        let orphans: Vec<String> = self
            .drafts
            .iter()
            .filter(|(key, value)| !value.is_empty() && orphan(key, &exists))
            .map(|(key, _)| key.clone())
            .collect();
        for key in orphans {
            log::info!("Kept a draft with no thread for recovery");
            self.keep_row(&key);
        }
    }

    fn keep_row(&mut self, key: &str) {
        let text = self.read(key);
        if text.is_empty() {
            return;
        }
        let Some(serial) = last_serial(&self.drafts).checked_add(1) else {
            log::warn!("draft recovery IDs are exhausted; the draft is kept in place");
            return;
        };
        let kept = format!("{PREFIX}{serial:020}:{key}");
        let text: gpui_kit::SharedString = text.to_owned().into();
        self.write([(kept, text), (key.to_owned(), "".into())]);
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
