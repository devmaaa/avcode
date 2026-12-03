//! Write the converted events with the engine's usual thread log recorder.

mod queries;
mod system;

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader};
use std::path::{Path, PathBuf};

use avcode_events::{
    DriverSpec, PermissionMode, PermissionModeCause, Seq, ThreadEvent, ThreadId, ThreadInfo,
    ThreadLogEntry,
};
use avcode_storage::ThreadRecord;
use serde::{Deserialize, Serialize};

use crate::event_delivery;
use crate::thread_log::LogError;
use crate::thread_log::recording::{ThreadLogRecorder, now_ms};
use crate::thread_store::{StorageConfig, ThreadStore};

use super::records::{Converter, Event, Records};

pub use queries::{Page, replay_turns};
pub use system::{heap_in_use, process_footprint, process_memory};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const DATABASE: &str = "threads.sqlite";
const MANIFEST: &str = "counts.json";
const RESERVE: u64 = 15 * 1024 * 1024 * 1024;

#[derive(Debug)]
pub struct Data {
    folder: PathBuf,
}

impl Data {
    /// Only accept a named directory directly inside the isolated target folder.
    pub fn open(folder: &Path) -> Result<Self> {
        let folder = fs::canonicalize(folder)?;
        if folder.parent() != Some(root()?.as_path()) || !folder.join(MANIFEST).is_file() {
            return Err("use a converted data folder under target/real-session".into());
        }
        for path in [folder.join(MANIFEST), folder.join(DATABASE)] {
            if !fs::symlink_metadata(path)?.file_type().is_file() {
                return Err("converted data must contain regular files".into());
            }
        }
        Ok(Self { folder })
    }

    pub fn database(&self) -> PathBuf {
        self.folder.join(DATABASE)
    }

    pub fn counts(&self) -> Result<Import> {
        Ok(serde_json::from_reader(File::open(
            self.folder.join(MANIFEST),
        )?)?)
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Import {
    pub available_sessions: usize,
    pub sessions: Vec<Session>,
    pub sqlite_bytes: u64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Session {
    pub index: usize,
    pub source_records: u64,
    pub source_bytes: u64,
    pub entries: u64,
    pub log_bytes: u64,
    pub payloads: u64,
    pub payload_bytes: u64,
    pub records: Records,
    pub refused: Option<String>,
    pub pages_128: Vec<Page>,
    pub pages_512: Vec<Page>,
}

impl Session {
    pub fn id(&self) -> ThreadId {
        thread_id(self.index)
    }
}

pub fn convert(source: &Path, name: &str) -> Result<Import> {
    let sources = sources(source)?;
    if sources.is_empty() {
        return Err("no saved session files".into());
    }
    if name.is_empty()
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        return Err("choose a data folder name using only letters, digits and hyphens".into());
    }
    let folder = root()?.join(name);
    system::private_directory(&folder)?;
    fs::create_dir(folder.join("working-folder"))?;
    let database = folder.join(DATABASE);
    let (events, consumer) = event_delivery::channel();
    events.close();
    drop(consumer);
    let (store, _, writer) =
        ThreadStore::start(StorageConfig::Disk(database.clone()), events.clone())?;
    let runtime = tokio::runtime::Builder::new_current_thread().build()?;
    let mut sessions = Vec::new();
    for (index, (size, path)) in sources.iter().enumerate() {
        if system::available(&folder)? < RESERVE.saturating_add(size.saturating_mul(4)) {
            break;
        }
        let session = runtime.block_on(import(index + 1, path, &folder, &store, &events))?;
        sessions.push(session);
    }
    drop(writer);
    if sessions.is_empty() {
        return Err("insufficient free space above the 15 GiB reserve".into());
    }
    queries::complete(&database, &mut sessions)?;
    let counts = Import {
        available_sessions: sources.len(),
        sessions,
        sqlite_bytes: fs::metadata(&database)?.len(),
    };
    serde_json::to_writer(File::create(folder.join(MANIFEST))?, &counts)?;
    Ok(counts)
}

async fn import(
    index: usize,
    path: &Path,
    folder: &Path,
    store: &ThreadStore,
    events: &event_delivery::EventSender,
) -> Result<Session> {
    let id = thread_id(index);
    let working_directory = folder.join("working-folder").to_string_lossy().into_owned();
    let time = now_ms();
    let thread_record = ThreadRecord {
        info: ThreadInfo {
            id: id.clone(),
            parent: None,
            driver: DriverSpec::Claude,
        },
        working_directory: Some(working_directory.clone()),
        harness_session_id: None,
        title: "New thread".into(),
        model: None,
        permission_mode: PermissionMode::Ask,
        created_at_ms: time,
        updated_at_ms: time,
        projection: Default::default(),
    };
    let mode = ThreadLogEntry {
        seq: Seq::FIRST,
        time_ms: time,
        event: ThreadEvent::PermissionModeChanged {
            requested: PermissionMode::Ask,
            effective: PermissionMode::Ask,
            cause: PermissionModeCause::Person,
        },
    };
    store.create(thread_record, vec![mode], None).await?;
    let mut log = ThreadLogRecorder::new(id, store.clone(), Some(Seq::FIRST), events.clone())
        .with_working_directory(Some(working_directory));
    let mut reader = BufReader::new(File::open(path)?);
    let mut line = Vec::new();
    let mut converter = Converter::default();
    let mut refused = None;
    let mut source_records = 0;
    let mut source_bytes = 0;
    loop {
        let bytes = reader.read_until(b'\n', &mut line)?;
        if bytes == 0 {
            break;
        }
        source_records += 1;
        source_bytes += bytes as u64;
        if refused.is_none()
            && let Err(error) = import_line(&line, &mut converter, &mut log).await
        {
            refused = Some(error);
        }
        line.clear();
    }
    if refused.is_none()
        && let Err(error) = record(&mut log, converter.finish()).await
    {
        refused = Some(format!("end of file: {:?}", error.kind));
    }
    Ok(Session {
        index,
        source_records,
        source_bytes,
        refused,
        entries: 0,
        log_bytes: 0,
        payloads: 0,
        payload_bytes: 0,
        records: converter.records,
        pages_128: Vec::new(),
        pages_512: Vec::new(),
    })
}

async fn import_line(
    line: &[u8],
    converter: &mut Converter,
    log: &mut ThreadLogRecorder,
) -> std::result::Result<(), String> {
    let Ok(row) = serde_json::from_slice(line) else {
        *converter
            .records
            .kinds
            .entry("invalid JSON".into())
            .or_default() += 1;
        return Ok(());
    };
    let (kind, events) = converter.record(row);
    record(log, events)
        .await
        .map_err(|error| format!("{kind}: {:?}", error.kind))
}

async fn record(
    log: &mut ThreadLogRecorder,
    events: Vec<Event>,
) -> std::result::Result<(), LogError> {
    let mut batch = Vec::new();
    for event in events {
        match event {
            Event::Thread(event) => batch.push(*event),
            Event::Open(text) => {
                log.record_batch(std::mem::take(&mut batch)).await?;
                let opening = log.next_seq();
                log.begin(text).await?;
                log.record_turn_context(opening).await?;
            }
        }
    }
    log.record_batch(batch).await
}

fn thread_id(index: usize) -> ThreadId {
    ThreadId::new(format!("saved-{index:03}"))
}

fn root() -> io::Result<PathBuf> {
    let target = fs::canonicalize("target")?;
    let root = target.join("real-session");
    if !fs::symlink_metadata(&root)?.file_type().is_dir() {
        return Err(io::Error::other("target/real-session must be a directory"));
    }
    Ok(root)
}

fn sources(source: &Path) -> io::Result<Vec<(u64, PathBuf)>> {
    if source.is_file() {
        return Ok(vec![(source.metadata()?.len(), source.to_owned())]);
    }
    let mut files = Vec::new();
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().is_some_and(|ext| ext == "jsonl") && entry.file_type()?.is_file() {
            files.push((entry.metadata()?.len(), path));
        }
    }
    files.sort_unstable_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    Ok(files)
}
