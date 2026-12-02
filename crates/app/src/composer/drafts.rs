//! Unsent prompts stored separately from preferences and the thread log.

use std::collections::BTreeMap;
use std::io;
use std::path::Path;

use avcode_events::ThreadId;
use gpui_kit::{App, AppContext as _, SharedString, Task};

mod database;
pub(crate) mod first;
mod legacy;
mod writer;

use writer::{Changes, Writer};

pub(crate) const MAX_DRAFT_BYTES: usize = 1024 * 1024;
/// What the person is told when an edit would take a draft past the limit.
pub(crate) const LIMIT_NOTICE: &str = "Drafts can contain up to 1 MiB. This edit was skipped.";

type Drafts = BTreeMap<String, SharedString>;

#[derive(Default)]
pub(crate) struct DraftFile {
    storage: Storage,
    drafts: Drafts,
    revision: u64,
}

#[derive(Default)]
enum Storage {
    #[default]
    Memory,
    Disk(Writer),
    Unavailable,
}

impl DraftFile {
    pub(crate) fn open(path: &Path) -> Self {
        match database::open(path) {
            Ok((connection, drafts)) => {
                let storage = Writer::start(connection).map_or_else(
                    |error| {
                        log::warn!("Could not start the composer drafts writer: {error}");
                        Storage::Unavailable
                    },
                    Storage::Disk,
                );
                Self {
                    storage,
                    drafts,
                    revision: 0,
                }
            }
            Err(error) => {
                log::warn!("Could not open composer drafts: {error}");
                Self {
                    storage: Storage::Unavailable,
                    ..Self::default()
                }
            }
        }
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
        let mut changes = Changes::new();
        for (key, value) in edits {
            if self.read(&key) == value.as_ref() {
                continue;
            }
            if value.is_empty() {
                self.drafts.remove(&key);
            } else {
                self.drafts.insert(key.clone(), value.clone());
            }
            changes.insert(key, value);
        }
        if changes.is_empty() {
            return;
        }
        self.revision += 1;
        if let Storage::Disk(writer) = &self.storage {
            writer.save(changes);
        }
    }

    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    pub(crate) fn flush_in_background(&self, cx: &App) -> Task<io::Result<()>> {
        match &self.storage {
            Storage::Memory => Task::ready(Ok(())),
            Storage::Disk(writer) => {
                let writer = writer.clone();
                cx.background_spawn(async move { writer.flush() })
            }
            Storage::Unavailable if self.revision == 0 => Task::ready(Ok(())),
            Storage::Unavailable => Task::ready(Err(unavailable())),
        }
    }

    /// The normal quit path has already checked its flush before quitting.
    /// This also attempts a final save on a platform-initiated shutdown.
    pub(crate) fn flush_on_shutdown(&self, cx: &App) {
        if let Storage::Disk(writer) = &self.storage {
            let writer = writer.clone();
            cx.on_app_quit(move |cx| {
                let writer = writer.clone();
                cx.background_spawn(async move {
                    if let Err(error) = writer.flush() {
                        log::warn!("Could not flush drafts on shutdown: {error}");
                    }
                })
            })
            .detach();
        }
    }

    #[cfg(test)]
    fn flush(&self) -> io::Result<()> {
        match &self.storage {
            Storage::Disk(writer) => writer.flush(),
            Storage::Unavailable => Err(unavailable()),
            Storage::Memory => Ok(()),
        }
    }
}

fn unavailable() -> io::Error {
    io::Error::other("composer draft storage is unavailable")
}

pub(crate) fn accepts_edit(bytes: usize, replaced: usize, inserted: usize) -> bool {
    bytes.saturating_sub(replaced).saturating_add(inserted) <= MAX_DRAFT_BYTES
}

#[cfg(test)]
mod tests;
