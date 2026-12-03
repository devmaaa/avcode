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
    /// The store's path, for the recovery files at shutdown.
    path: Option<std::path::PathBuf>,
    /// Each changed row's newest value and revision, until the store has
    /// committed that revision: what a shutdown must keep.
    unsaved: BTreeMap<String, (SharedString, u64)>,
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
            let saved = writer.saved_revision();
            self.unsaved.retain(|_, (_, revision)| *revision > saved);
            for (key, value) in &changes {
                self.unsaved
                    .insert(key.clone(), (value.clone(), self.revision));
            }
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

    /// Platform termination, which avcode cannot refuse. The unsaved edits
    /// are written at once to new recovery files beside the store, while
    /// the store saves them too; both get at most `bound`. If the store
    /// saved them in time, the files are removed. Never joins the writer.
    ///
    /// The files this shutdown writes are its writer's own: if its flush
    /// reopens a failed store, it does not import them, so a draft is not
    /// both saved live and offered; they stay for the next start, whose
    /// import consumes a row the store's save put in place after all.
    pub(crate) fn save_at_shutdown(&mut self, deadline: std::time::Instant) {
        let file = std::mem::take(self);
        let Some(writer) = file.writer else {
            return;
        };
        let saved_revision = writer.saved_revision();
        let rows = unsaved::rows(
            &file
                .unsaved
                .into_iter()
                .filter(|(_, (_, revision))| *revision > saved_revision)
                .map(|(key, (value, _))| (key, value))
                .collect(),
        );
        if file.revision <= saved_revision && rows.is_empty() {
            writer.detach();
            return;
        }
        // The files first, so a stalled store cannot use up their time.
        let written = file
            .path
            .as_deref()
            .filter(|_| !rows.is_empty())
            .and_then(|store| {
                let session = unsaved::session(store);
                writer.own_session(session.clone());
                unsaved::start_write(store, &session, rows)
            });
        let flushed = writer.ask_flush().ok();
        let files = written.and_then(|written| {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            written.recv_timeout(left).ok()
        });
        let saved = flushed
            .and_then(|answer| answer.wait_until(deadline))
            .is_some_and(|result| result.is_ok());
        match (saved, files) {
            (true, Some(files)) => unsaved::remove(&files),
            (true, None) => {}
            (false, Some(files)) if !files.is_empty() => {
                log::warn!("Drafts not saved at shutdown were kept in recovery files");
            }
            (false, _) => log::error!("Drafts not saved at shutdown could not be kept"),
        }
        writer.detach();
    }

    /// Quit without saving: drops the store without waiting for its
    /// writer, and cancels every edit it was still to write.
    pub(crate) fn quit_without_saving(&mut self) {
        if let Some(writer) = std::mem::take(self).writer {
            writer.cancel();
        }
    }

    /// Recovery files whose import failed (no room, a busy store), with the
    /// reason: a Retry tries them again.
    pub(crate) fn waiting_recovery(&self) -> Vec<(std::path::PathBuf, String)> {
        self.writer
            .as_ref()
            .map(Writer::waiting)
            .unwrap_or_default()
    }

    /// Recovery files kept because they could not be read back.
    pub(crate) fn damaged_recovery(&self) -> Vec<std::path::PathBuf> {
        self.writer
            .as_ref()
            .map(Writer::damaged)
            .unwrap_or_default()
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
