//! The synchronous storage operations run by the request receiver.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::event_delivery::EventSender;
use crate::thread_log::{LogError, LogStore, ThreadLog};
use avcode_events::{
    ReplayPage, Seq, ThreadEvent, ThreadId, ThreadLogEntry, ThreadLogPage, ThreadSummary,
    ToolCallId,
};
use avcode_storage::{
    StorageError, Store, ThreadRecord, immediately_resolved, project, title_of_tool,
};

use super::writer::retry_locked;

pub(super) struct Backend {
    pub(super) tables: Tables,
    pub(super) stopped_on_save: HashSet<ThreadId>,
    pub(super) events: EventSender,
}

pub(super) enum Tables {
    Memory(MemoryThreads),
    Disk(Store),
}

pub(super) struct MemoryThreads {
    log_store: Arc<dyn LogStore>,
    pub(super) threads: HashMap<ThreadId, MemoryThread>,
    used_ids: HashSet<ThreadId>,
    pub(super) activity_order: u64,
    pub(super) catalogues: Vec<avcode_events::HarnessCatalogue>,
}

pub(super) struct MemoryThread {
    pub(super) record: ThreadRecord,
    pub(super) control: avcode_storage::MemoryControl,
    pub(super) recovery: super::memory_recovery::MemoryRecovery,
    pub(super) log: Box<dyn ThreadLog>,
}

impl MemoryThreads {
    pub(super) fn new(log_store: Arc<dyn LogStore>) -> Self {
        Self {
            log_store,
            threads: HashMap::new(),
            used_ids: HashSet::new(),
            activity_order: 0,
            catalogues: Vec::new(),
        }
    }

    pub(super) fn prepare(
        &self,
        record: ThreadRecord,
        entries: &[ThreadLogEntry],
    ) -> Result<MemoryThread, LogError> {
        if self.used_ids.contains(&record.info.id) {
            return Err(LogError::new("the thread id has already been assigned"));
        }
        let log = self.log_store.open(&record.info.id)?;
        let mut thread = MemoryThread {
            record,
            log,
            control: Default::default(),
            recovery: Default::default(),
        };
        thread.append(entries)?;
        thread.sync_control()?;
        Ok(thread)
    }

    pub(super) fn insert(&mut self, mut thread: MemoryThread) -> ThreadSummary {
        let id = thread.record.info.id.clone();
        self.used_ids.insert(id.clone());
        self.activity_order += 1;
        thread.record.projection.activity_order = self.activity_order;
        let summary = thread.record.summary();
        self.threads.insert(id, thread);
        summary
    }

    pub(super) fn get(&self, thread: &ThreadId) -> Result<&MemoryThread, LogError> {
        self.threads.get(thread).ok_or_else(|| missing(thread))
    }

    pub(super) fn get_mut(&mut self, thread: &ThreadId) -> Result<&mut MemoryThread, LogError> {
        self.threads.get_mut(thread).ok_or_else(|| missing(thread))
    }
}

impl Backend {
    pub(super) fn new(tables: Tables, events: EventSender) -> Self {
        Self {
            tables,
            stopped_on_save: HashSet::new(),
            events,
        }
    }

    pub(super) fn create(
        &mut self,
        record: ThreadRecord,
        entries: &[ThreadLogEntry],
    ) -> Result<ThreadSummary, LogError> {
        match &mut self.tables {
            Tables::Disk(store) => Ok(retry_locked(|| {
                store.create_thread_with_entries(&record, entries)
            })?),
            Tables::Memory(memory) => {
                let thread = memory.prepare(record, entries)?;
                Ok(memory.insert(thread))
            }
        }
    }

    pub(super) fn used_thread_id(&self, id: &ThreadId) -> Result<bool, LogError> {
        match &self.tables {
            Tables::Disk(store) => Ok(retry_locked(|| store.used_thread_id(id))?),
            Tables::Memory(memory) => Ok(memory.used_ids.contains(id)),
        }
    }

    pub(super) fn list(&self) -> Result<Vec<ThreadRecord>, LogError> {
        match &self.tables {
            Tables::Disk(store) => Ok(retry_locked(|| store.list_threads())?),
            Tables::Memory(memory) => {
                Ok(memory.threads.values().map(|t| t.record.clone()).collect())
            }
        }
    }

    pub(super) fn thread(&self, id: &ThreadId) -> Result<ThreadRecord, LogError> {
        match &self.tables {
            Tables::Disk(store) => retry_locked(|| store.thread(id))?.ok_or_else(|| missing(id)),
            Tables::Memory(memory) => Ok(memory.get(id)?.record.clone()),
        }
    }

    pub(super) fn set_harness_session_id(
        &mut self,
        id: &ThreadId,
        session_id: &str,
        time_ms: u64,
    ) -> Result<(), LogError> {
        match &mut self.tables {
            Tables::Disk(store) => Ok(retry_locked(|| {
                store.set_harness_session_id(id, session_id, time_ms)
            })?),
            Tables::Memory(memory) => {
                let record = &mut memory.get_mut(id)?.record;
                record.harness_session_id = Some(session_id.to_owned());
                record.updated_at_ms = record.updated_at_ms.max(time_ms);
                Ok(())
            }
        }
    }

    pub(super) fn replace_harness_session(
        &mut self,
        thread: &ThreadId,
        id: &str,
        notice: &ThreadLogEntry,
    ) -> Result<(), LogError> {
        let entries = std::slice::from_ref(notice);
        match &mut self.tables {
            Tables::Disk(store) => {
                retry_locked(|| store.replace_harness_session(thread, id, notice))?;
            }
            Tables::Memory(_) => {
                self.append_memory(thread, entries)?;
                self.set_harness_session_id(thread, id, notice.time_ms)?;
            }
        }
        self.publish_entries(thread, entries, true);
        Ok(())
    }

    pub(super) fn append_memory(
        &mut self,
        id: &ThreadId,
        entries: &[ThreadLogEntry],
    ) -> Result<(), LogError> {
        let Tables::Memory(memory) = &mut self.tables else {
            return Err(LogError::new("expected an in-memory thread log"));
        };
        let order = memory.activity_order + 1;
        let thread = memory.get_mut(id)?;
        if thread.append(entries)? {
            thread.record.projection.activity_order = order;
            memory.activity_order = order;
        }
        Ok(())
    }

    pub(super) fn read_page(
        &self,
        id: &ThreadId,
        after: Option<Seq>,
        range: ReplayPage,
    ) -> Result<ThreadLogPage, LogError> {
        match &self.tables {
            Tables::Disk(store) => Ok(retry_locked(|| store.read_page(id, after, range))?),
            Tables::Memory(memory) => memory.get(id)?.log.read_page(after, range),
        }
    }

    pub(super) fn read_permission_entry(
        &self,
        id: &ThreadId,
        seq: Seq,
    ) -> Result<Option<ThreadLogEntry>, LogError> {
        let entry = match &self.tables {
            Tables::Disk(store) => retry_locked(|| store.read_permission_entry(id, seq))?,
            Tables::Memory(memory) => memory.get(id)?.log.read_entry(seq)?,
        };
        Ok(
            entry.map(|entry| match avcode_storage::preview_tool_entry(&entry) {
                std::borrow::Cow::Owned(preview) => preview,
                std::borrow::Cow::Borrowed(_) => entry,
            }),
        )
    }

    pub(super) fn permission_original_matches(
        &self,
        id: &ThreadId,
        entry: &ThreadLogEntry,
    ) -> Result<bool, LogError> {
        if !avcode_storage::permission_original_required(entry) {
            return Ok(true);
        }
        match &self.tables {
            Tables::Disk(store) => Ok(retry_locked(|| {
                store.permission_original_matches(id, entry)
            })?),
            Tables::Memory(memory) => {
                Ok(memory
                    .get(id)?
                    .log
                    .read_entry(entry.seq)?
                    .is_some_and(|original| {
                        avcode_storage::permission_original_matches(entry, &original.event)
                    }))
            }
        }
    }

    pub(super) fn read_tool_content(
        &self,
        id: &ThreadId,
        seq: Seq,
    ) -> Result<avcode_storage::ToolReview, LogError> {
        match &self.tables {
            Tables::Disk(store) => Ok(retry_locked(|| store.read_tool_review(id, seq))?),
            Tables::Memory(memory) => Ok(memory
                .get(id)?
                .log
                .read_entry(seq)?
                .map(|entry| avcode_storage::bounded_tool_review(entry.event))
                .unwrap_or_default()),
        }
    }

    pub(super) fn read_after(
        &self,
        id: &ThreadId,
        after: Option<Seq>,
    ) -> Result<Vec<ThreadLogEntry>, LogError> {
        match &self.tables {
            Tables::Disk(store) => Ok(retry_locked(|| store.read_after(id, after))?),
            Tables::Memory(memory) => Ok(memory
                .get(id)?
                .log
                .read_after(after)?
                .into_iter()
                .map(|entry| match avcode_storage::preview_tool_entry(&entry) {
                    std::borrow::Cow::Owned(preview) => preview,
                    std::borrow::Cow::Borrowed(_) => entry,
                })
                .collect()),
        }
    }
}

impl MemoryThread {
    pub(super) fn sync_control(&mut self) -> Result<(), LogError> {
        // Prepared test logs can supply entries as part of their own append.
        // The ordinary in-memory log already matches the control watermark.
        while self.control.summary.last < self.log.last_seq() {
            let page = self.log.read_page(
                self.control.summary.last,
                ReplayPage {
                    before: None,
                    forward: true,
                    limit: 128,
                },
            )?;
            if page.entries.is_empty() {
                return Err(LogError::new("the in-memory thread log is missing entries"));
            }
            for entry in &page.entries {
                self.control.observe(entry);
                self.recovery.observe(&entry.event);
            }
        }
        Ok(())
    }

    pub(super) fn append(&mut self, entries: &[ThreadLogEntry]) -> Result<bool, LogError> {
        let titles = self.permission_titles(entries)?;
        let previous = if self.record.info.parent.is_some()
            && entries
                .iter()
                .any(|entry| self.record.projection.starting_tool(&entry.event).is_some())
        {
            self.log
                .read_after(self.record.projection.turn_started_seq)?
        } else {
            Vec::new()
        };
        self.log.append_batch(entries)?;
        let mut activity_changed = false;
        for (index, entry) in entries.iter().enumerate() {
            let next = entries.get(index + 1).map(|entry| &entry.event);
            let title = match &entry.event {
                ThreadEvent::PermissionRequest {
                    tool_call,
                    subagent,
                    ..
                } => titles
                    .get(subagent)
                    .and_then(|titles| titles.get(tool_call))
                    .map(String::as_str),
                _ if self.record.info.parent.is_some() => self
                    .record
                    .projection
                    .starting_tool(&entry.event)
                    .and_then(|id| {
                        previous
                            .iter()
                            .chain(&entries[..index])
                            .rev()
                            .find_map(|entry| running_title(id, &entry.event))
                    }),
                _ => None,
            };
            activity_changed |= project(
                &mut self.record,
                entry,
                title,
                immediately_resolved(&entry.event, next),
            );
            self.control.observe(entry);
            let inline = avcode_storage::preview_tool_entry(entry);
            self.recovery.observe(&inline.event);
            self.record.updated_at_ms = self.record.updated_at_ms.max(entry.time_ms);
        }
        Ok(activity_changed)
    }

    fn permission_titles(&self, entries: &[ThreadLogEntry]) -> Result<ToolTitles, LogError> {
        let mut titles = ToolTitles::new();
        if entries
            .iter()
            .any(|entry| matches!(entry.event, ThreadEvent::PermissionRequest { .. }))
        {
            let selected = self
                .log
                .read_after(self.record.projection.turn_started_seq)?;
            for entry in selected.iter().chain(entries) {
                if let Some(((subagent, id), title)) = title_of_tool(&entry.event) {
                    titles
                        .entry(subagent.map(str::to_owned))
                        .or_default()
                        .insert(id.clone(), title.to_owned());
                }
            }
        }
        Ok(titles)
    }
}

fn running_title<'a>(id: &ToolCallId, event: &'a ThreadEvent) -> Option<&'a str> {
    use avcode_events::ToolKind;
    let (kind, title) = match event {
        ThreadEvent::ToolCall(call) if &call.id == id => {
            (Some(call.kind), Some(call.title.as_str()))
        }
        ThreadEvent::ToolCallUpdate(update) if &update.id == id => {
            (update.kind, update.title.as_deref())
        }
        _ => return None,
    };
    if kind == Some(ToolKind::Execute) {
        Some("Run command")
    } else {
        title
    }
}

type ToolTitles = HashMap<Option<String>, HashMap<ToolCallId, String>>;

fn missing(thread: &ThreadId) -> LogError {
    StorageError::ThreadNotFound(thread.clone()).into()
}
