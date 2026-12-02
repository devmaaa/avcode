//! Unsent prompts stored separately from preferences and the thread log.

use std::collections::BTreeMap;
use std::io;
use std::path::Path;

use avcode_engine::DataFolderLease;
use avcode_events::ThreadId;
use gpui_kit::{App, AppContext as _, SharedString, Task};

mod database;
pub(crate) mod first;
mod legacy;
pub(crate) mod recovery;
mod writer;
#[cfg(feature = "snapshots")]
pub(crate) use writer::STALL;

use writer::{Changes, Writer};

pub(crate) const MAX_DRAFT_BYTES: usize = 1024 * 1024;
/// What the person is told when an edit would take a draft past the limit.
pub(crate) const LIMIT_NOTICE: &str = "Drafts can contain up to 1 MiB. This edit was skipped.";
pub(crate) const SAVE_DEADLINE: std::time::Duration =
    writer::SAVE_INTERVAL.saturating_add(writer::BUSY_BUDGET);

type Drafts = BTreeMap<String, SharedString>;

#[derive(Default)]
pub(crate) struct DraftFile {
    writer: Option<Writer>,
    drafts: Drafts,
    revision: u64,
    in_flight: Option<ThreadId>,
    unreadable: bool,
    /// While a background flush is out: every edit made since it left,
    /// laid again over the rows a reopen returns.
    flushing: Option<Changes>,
}

impl DraftFile {
    pub(crate) fn open(path: &Path, lease: DataFolderLease) -> io::Result<Self> {
        let (writer, drafts) = Writer::start(path.to_owned(), Some(lease))?;
        Ok(Self {
            writer: Some(writer),
            unreadable: drafts.is_none(),
            drafts: drafts.unwrap_or_default(),
            ..Self::default()
        })
    }

    pub(crate) fn get(&self, thread: &ThreadId) -> &str {
        self.read(&thread.0)
    }

    pub(crate) fn set(&mut self, thread: &ThreadId, draft: impl Into<SharedString>) {
        let draft = draft.into();
        if draft.len() <= MAX_DRAFT_BYTES {
            self.write([(thread.0.clone(), draft)]);
        }
    }

    fn read(&self, key: &str) -> &str {
        self.drafts.get(key).map_or("", AsRef::as_ref)
    }

    fn write(&mut self, edits: impl IntoIterator<Item = (String, SharedString)>) {
        let changes: Changes = edits
            .into_iter()
            .filter(|(key, value)| self.read(key) != value.as_ref())
            .collect();
        if changes.is_empty() {
            return;
        }
        apply_changes(&mut self.drafts, &changes);
        if let Some(since) = &mut self.flushing {
            since.extend(
                changes
                    .iter()
                    .map(|(key, value)| (key.clone(), value.clone())),
            );
        }
        self.revision += 1;
        if let Some(writer) = &self.writer {
            writer.save(changes, self.revision);
        }
    }

    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    pub(crate) fn dirty(&self) -> bool {
        self.writer
            .as_ref()
            .is_some_and(|writer| !writer.saved(self.revision))
    }

    pub(crate) fn failed(&self) -> bool {
        self.writer.as_ref().is_some_and(Writer::failed)
    }

    pub(crate) fn unreadable(&self) -> bool {
        self.unreadable
    }

    /// Starts saving every edit so far off the window's thread; a failed
    /// store is reopened. Hand the result to [`Self::end_flush`].
    pub(crate) fn begin_flush(&mut self, cx: &App) -> Task<io::Result<Option<Drafts>>> {
        let Some(writer) = self.writer.clone() else {
            return Task::ready(Ok(None));
        };
        self.flushing.get_or_insert_default();
        cx.background_spawn(async move { writer.flush() })
    }

    /// Takes a background flush's result. Returns whether reopening made
    /// previously unreadable rows available; the edits made while the
    /// flush was out stay on top of them.
    pub(crate) fn end_flush(&mut self, result: io::Result<Option<Drafts>>) -> io::Result<bool> {
        // A file opened after the flush left takes nothing from it.
        let Some(since) = self.flushing.take() else {
            return result.map(|_| false);
        };
        let Some(mut rows) = result? else {
            return Ok(false);
        };
        apply_changes(&mut rows, &since);
        self.drafts = rows;
        self.unreadable = false;
        Ok(true)
    }

    /// Saves on the calling thread, which waits. Only for platform shutdown,
    /// where nothing else is left to run, and for the tests.
    /// Returns whether reopening made previously unreadable rows available.
    pub(crate) fn flush(&mut self) -> io::Result<bool> {
        let Some(writer) = &self.writer else {
            return Ok(false);
        };
        let Some(rows) = writer.flush()? else {
            return Ok(false);
        };
        self.drafts = rows;
        self.unreadable = false;
        Ok(true)
    }

    pub(crate) fn flush_in_background(&self, cx: &App) -> Task<io::Result<()>> {
        match &self.writer {
            Some(writer) if self.dirty() => {
                let writer = writer.clone();
                cx.background_spawn(async move { writer.flush().map(drop) })
            }
            _ => Task::ready(Ok(())),
        }
    }
}

fn apply_changes(drafts: &mut Drafts, changes: &Changes) {
    for (key, value) in changes {
        if value.is_empty() {
            drafts.remove(key);
        } else {
            drafts.insert(key.clone(), value.clone());
        }
    }
}

pub(crate) fn accepts_edit(bytes: usize, replaced: usize, inserted: usize) -> bool {
    bytes.saturating_sub(replaced).saturating_add(inserted) <= MAX_DRAFT_BYTES
}

#[cfg(test)]
mod tests;
