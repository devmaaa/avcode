//! Unsent prompts stored separately from preferences and the thread log.

use std::collections::BTreeMap;
use std::future::Future;
use std::io;
use std::path::Path;

use avcode_engine::DataFolderLease;
use avcode_events::ThreadId;
use gpui_kit::SharedString;

mod database;
pub(crate) mod first;
mod legacy;
pub(crate) mod recovery;
mod unsaved;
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
    /// The store's path, for the unsaved-drafts file at shutdown.
    path: Option<std::path::PathBuf>,
    /// While a background flush is out: every edit made since it left,
    /// laid again over the rows a reopen returns.
    flushing: Option<Changes>,
}

impl DraftFile {
    pub(crate) fn open(path: &Path, lease: DataFolderLease) -> io::Result<Self> {
        let (writer, drafts) = Writer::start(path.to_owned(), Some(lease))?;
        Ok(Self {
            path: Some(path.to_owned()),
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

    /// Asks the writer to save every edit so far; a failed store is
    /// reopened. The answer is awaited without holding any thread, so a
    /// stuck disk leaves it pending and a bounded wait can still end.
    /// Hand the result to [`Self::end_flush`].
    pub(crate) fn begin_flush(&mut self) -> impl Future<Output = writer::Flushed> + 'static {
        let asked = self.writer.as_ref().map(Writer::ask_flush);
        if asked.is_some() {
            self.flushing.get_or_insert_default();
        }
        async move {
            match asked {
                None => Ok(None),
                Some(Err(error)) => Err(error),
                Some(Ok(answer)) => answer.await.unwrap_or_else(|| Err(writer::unavailable())),
            }
        }
    }

    /// Platform termination, which avcode cannot refuse: waits for the store
    /// at most `bound`; what is still unsaved is written once to the
    /// unsaved-drafts file beside the store ([`unsaved`]). Never joins the
    /// writer.
    pub(crate) fn save_at_shutdown(&mut self, bound: std::time::Duration) {
        let deadline = std::time::Instant::now() + bound;
        let file = std::mem::take(self);
        let Some(writer) = file.writer else {
            return;
        };
        if !writer.saved(file.revision) {
            let saved = writer
                .ask_flush()
                .ok()
                .and_then(|answer| answer.wait_until(deadline))
                .is_some_and(|result| result.is_ok());
            if !saved {
                log::warn!("Could not save drafts during platform shutdown");
                if let Some(store) = &file.path {
                    unsaved::write(store, &file.drafts, deadline);
                }
            }
        }
        writer.abandon();
    }

    /// Drops the store without waiting for its writer, which may be stuck
    /// on the disk: for a quit the person chose without saving.
    pub(crate) fn abandon(&mut self) {
        if let Some(writer) = std::mem::take(self).writer {
            writer.abandon();
        }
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

    /// Saves on the calling thread, which waits: only for the tests.
    /// Returns whether reopening made previously unreadable rows available.
    #[cfg(test)]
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
