//! One background writer commits changed draft rows on a fixed cadence.

use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use avcode_engine::DataFolderLease;
use gpui_kit::SharedString;
use rusqlite::{Connection, ErrorCode};

use super::{Drafts, database, recovery};
use crate::answer::{self, Answer, Reply};

/// What a flush answers: rows read again when a failed store reopened.
pub(super) type Flushed = io::Result<Option<Drafts>>;

pub(super) const SAVE_INTERVAL: Duration = Duration::from_millis(300);
pub(super) const BUSY_BUDGET: Duration = Duration::from_millis(50);
const BUSY_RETRY: Duration = Duration::from_millis(5);
pub(super) type Changes = BTreeMap<String, SharedString>;

/// Off-screen checks hold every draft write here, as a stalled network
/// volume holds it.
#[cfg(feature = "snapshots")]
pub(crate) static STALL: Mutex<()> = Mutex::new(());

#[derive(Clone)]
pub(super) struct Writer(Arc<Worker>);

struct Worker {
    send: Sender<Message>,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

#[derive(Default)]
struct Shared {
    queued: Mutex<Edits>,
    saved: AtomicU64,
    failed: AtomicBool,
    /// The person chose to quit without saving: nothing more is written.
    cancelled: AtomicBool,
    /// Recovery files kept because they could not be read back.
    damaged: Mutex<Vec<PathBuf>>,
    /// Recovery files whose import failed, with the reason; a flush reopens
    /// the store and tries them again.
    waiting: Mutex<Vec<(PathBuf, String)>>,
    /// The sessions of recovery files this process's shutdown is writing:
    /// never imported by this writer.
    own: Mutex<Vec<String>>,
}

#[derive(Default)]
struct Edits {
    changes: Changes,
    revision: u64,
}

enum Message {
    Save(Instant),
    Flush(Reply<io::Result<Option<Drafts>>>),
    Stop,
}

impl Writer {
    pub(super) fn start(
        path: PathBuf,
        lease: Option<DataFolderLease>,
    ) -> io::Result<(Self, Option<Drafts>)> {
        let shared = Arc::new(Shared::default());
        let (connection, drafts) = match database::open(&path) {
            Ok((mut connection, mut drafts)) => {
                shared.imported(super::unsaved::import(
                    &path,
                    &mut connection,
                    &mut drafts,
                    &[],
                ));
                (Some(connection), Some(drafts))
            }
            Err(error) => {
                log::warn!("Could not open composer drafts: {error}");
                (None, None)
            }
        };
        let (send, receive) = mpsc::channel();
        shared.failed.store(connection.is_none(), Ordering::Release);
        let inbox = shared.clone();
        let thread = thread::Builder::new()
            .name("composer-drafts".into())
            .spawn(move || {
                let _lease = lease;
                run(&path, connection, &receive, &inbox);
            })?;
        Ok((
            Self(Arc::new(Worker {
                send,
                shared,
                thread: Some(thread),
            })),
            drafts,
        ))
    }

    pub(super) fn save(&self, changes: Changes, revision: u64) {
        let mut queued = self
            .0
            .shared
            .queued
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let wake = queued.changes.is_empty();
        queued.changes.extend(changes);
        queued.revision = revision;
        if wake && self.0.send.send(Message::Save(Instant::now())).is_err() {
            self.0.shared.failed.store(true, Ordering::Release);
        }
    }

    /// Asks for every queued edit to be saved now; a failed store is
    /// reopened. The answer comes from the writer's thread.
    pub(super) fn ask_flush(&self) -> io::Result<Answer<Flushed>> {
        let (reply, answer) = answer::channel();
        self.0
            .send
            .send(Message::Flush(reply))
            .map_err(|_| unavailable())?;
        Ok(answer)
    }

    /// [`Self::ask_flush`] and a blocking wait: only for the tests.
    #[cfg(test)]
    pub(super) fn flush(&self) -> io::Result<Option<Drafts>> {
        self.ask_flush()?
            .wait()
            .unwrap_or_else(|| Err(unavailable()))
    }

    /// Quit without saving: queued edits are dropped, and the writer checks
    /// again before any transaction, so nothing is written after the
    /// choice (a save already committed stays). Never waits for the thread.
    pub(super) fn cancel(self) {
        self.0.shared.cancelled.store(true, Ordering::Release);
        *self
            .0
            .shared
            .queued
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Edits::default();
        self.detach();
    }

    /// Lets the writer go without waiting for it; work it was given goes
    /// on. The thread is told to stop and is left to end on its own.
    pub(super) fn detach(self) {
        if let Ok(mut worker) = Arc::try_unwrap(self.0) {
            drop(worker.thread.take());
        }
    }

    /// The highest revision the store has committed.
    pub(super) fn saved_revision(&self) -> u64 {
        self.0.shared.saved.load(Ordering::Acquire)
    }

    /// Recovery files whose import failed, with the reason.
    pub(super) fn waiting(&self) -> Vec<(PathBuf, String)> {
        self.0
            .shared
            .waiting
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// The files of a shutdown this process writes are its own: this
    /// writer leaves them for the next start.
    pub(super) fn own_session(&self, session: String) {
        self.0
            .shared
            .own
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(session);
    }

    /// Recovery files kept because they could not be read back.
    pub(super) fn damaged(&self) -> Vec<PathBuf> {
        self.0
            .shared
            .damaged
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    pub(super) fn saved(&self, revision: u64) -> bool {
        self.0.shared.saved.load(Ordering::Acquire) >= revision
    }

    pub(super) fn failed(&self) -> bool {
        self.0.shared.failed.load(Ordering::Acquire)
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.send.send(Message::Stop);
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            log::error!("The composer drafts writer stopped unexpectedly");
        }
    }
}

pub(super) fn unavailable() -> io::Error {
    io::Error::new(
        io::ErrorKind::BrokenPipe,
        "the composer drafts writer is unavailable",
    )
}

impl Shared {
    fn imported(&self, imported: super::unsaved::Imported) {
        *self
            .damaged
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = imported.damaged;
        *self
            .waiting
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = imported.waiting;
    }

    fn import_waiting(&self) -> bool {
        !self
            .waiting
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_empty()
    }

    fn own(&self) -> Vec<String> {
        self.own
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
}

fn run(path: &Path, connection: Option<Connection>, messages: &Receiver<Message>, shared: &Shared) {
    let mut disk = Disk {
        needs_rows: connection.is_none(),
        connection,
    };
    let mut pending = Edits::default();
    while let Ok(message) = messages.recv() {
        let flush = match wait_until_due(message, Instant::now, |wait| messages.recv_timeout(wait))
        {
            Message::Stop => break,
            Message::Flush(reply) => Some(reply),
            Message::Save(_) => None,
        };
        if shared.cancelled() {
            break;
        }
        let queued = std::mem::take(
            &mut *shared
                .queued
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        pending.revision = pending.revision.max(queued.revision);
        pending.changes.extend(queued.changes);
        // A flush reopens a failed store, and tries recovery files whose
        // import failed again.
        let reopen =
            flush.is_some() && (shared.failed.load(Ordering::Acquire) || shared.import_waiting());
        let result = disk.save(path, &pending.changes, reopen, shared);
        shared.failed.store(result.is_err(), Ordering::Release);
        match &result {
            Ok(_) => {
                shared.saved.store(pending.revision, Ordering::Release);
                pending.changes.clear();
            }
            Err(error) => log::warn!("Could not save composer drafts: {error}"),
        }
        if let Some(reply) = flush {
            reply.send(result);
        }
    }
}

struct Disk {
    connection: Option<Connection>,
    needs_rows: bool,
}

impl Disk {
    /// Saves `pending`; `reopen` opens a failed store again first and
    /// imports its recovery files. Returns the rows when the window must
    /// take them (unreadable before, or recovery rows added).
    fn save(
        &mut self,
        path: &Path,
        pending: &Changes,
        reopen: bool,
        shared: &Shared,
    ) -> io::Result<Option<Drafts>> {
        #[cfg(feature = "snapshots")]
        drop(
            STALL
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        // Checked again after any wait, before a transaction starts.
        if shared.cancelled() {
            return Err(io::Error::other(
                "drafts are not saved: quit without saving",
            ));
        }
        if self.needs_rows && !reopen {
            return Err(unavailable());
        }
        let mut rows = if reopen {
            self.connection = None;
            let (mut connection, mut rows) = database::open(path)?;
            let imported = super::unsaved::import(path, &mut connection, &mut rows, &shared.own());
            let any = imported.any;
            shared.imported(imported);
            self.connection = Some(connection);
            (self.needs_rows || any).then_some(rows)
        } else {
            None
        };
        let connection = self.connection.as_mut().ok_or_else(unavailable)?;
        if let Some(rows) = &mut rows {
            let writes = if self.needs_rows {
                recovery::protect_unseen(rows, pending)?
            } else {
                pending.clone()
            };
            save_rows(connection, &writes)?;
            super::apply_changes(rows, &writes);
            self.needs_rows = false;
        } else {
            save_rows(connection, pending)?;
        }
        Ok(rows)
    }
}

fn save_rows(connection: &mut Connection, writes: &Changes) -> io::Result<()> {
    if writes.is_empty() {
        return Ok(());
    }
    retry_busy(
        || database::write(connection, writes),
        Instant::now,
        thread::sleep,
    )
    .map_err(io::Error::other)
}

fn retry_busy(
    mut operation: impl FnMut() -> rusqlite::Result<()>,
    now: impl Fn() -> Instant,
    sleep: impl Fn(Duration),
) -> rusqlite::Result<()> {
    let deadline = now() + BUSY_BUDGET;
    loop {
        let result = operation();
        let busy = result.as_ref().is_err_and(|error| {
            matches!(
                error.sqlite_error_code(),
                Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked)
            )
        });
        let remaining = deadline.saturating_duration_since(now());
        if !busy || remaining.is_zero() {
            return result;
        }
        sleep(remaining.min(BUSY_RETRY));
    }
}

fn wait_until_due(
    message: Message,
    now: impl Fn() -> Instant,
    mut receive: impl FnMut(Duration) -> Result<Message, mpsc::RecvTimeoutError>,
) -> Message {
    let Message::Save(queued) = message else {
        return message;
    };
    let deadline = queued + SAVE_INTERVAL;
    while let Some(remaining) = deadline.checked_duration_since(now()) {
        match receive(remaining) {
            Ok(Message::Save(_)) => {}
            Ok(other) => return other,
            Err(mpsc::RecvTimeoutError::Disconnected) => return Message::Stop,
            Err(mpsc::RecvTimeoutError::Timeout) => break,
        }
    }
    message
}

#[cfg(test)]
mod cadence_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_write_is_reported_and_can_be_retried() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("drafts");
        database::open(&path).unwrap();
        let blocker = Connection::open(path.with_extension("sqlite3")).unwrap();
        blocker
            .execute_batch(
                "CREATE TRIGGER refuse BEFORE INSERT ON drafts
            BEGIN SELECT RAISE(ABORT, 'test fault'); END;",
            )
            .unwrap();
        let (writer, _) = Writer::start(path.clone(), None).unwrap();
        writer.save(Changes::from([("thread".into(), "kept".into())]), 1);
        assert!(writer.flush().is_err());
        blocker.execute("DROP TRIGGER refuse", []).unwrap();
        writer.flush().unwrap();
        assert_eq!(database::open(&path).unwrap().1["thread"], "kept");
    }

    #[test]
    fn a_missing_writer_cannot_acknowledge_a_flush() {
        let (send, receive) = mpsc::channel();
        drop(receive);
        let writer = Writer(Arc::new(Worker {
            send,
            shared: Arc::default(),
            thread: None,
        }));
        assert_eq!(
            writer.flush().unwrap_err().kind(),
            io::ErrorKind::BrokenPipe
        );
    }

    #[test]
    fn abandoning_never_waits_for_a_stuck_writer() {
        let (send, receive) = mpsc::channel();
        let stuck = thread::spawn(move || {
            // A writer held by the disk: it reads nothing for a long time.
            thread::sleep(Duration::from_secs(5));
            drop(receive);
        });
        let writer = Writer(Arc::new(Worker {
            send,
            shared: Arc::default(),
            thread: Some(stuck),
        }));
        let started = Instant::now();
        writer.detach();
        assert!(started.elapsed() < Duration::from_millis(500));
    }

    #[test]
    fn repeated_edits_leave_one_pending_value_per_key_and_one_wake() {
        let (send, receive) = mpsc::channel();
        let writer = Writer(Arc::new(Worker {
            send,
            shared: Arc::default(),
            thread: None,
        }));
        for i in 0..1_000 {
            writer.save(Changes::from([("thread".into(), i.to_string().into())]), 1);
        }
        assert_eq!(receive.try_iter().count(), 1);
        assert_eq!(
            writer.0.shared.queued.lock().unwrap().changes,
            Changes::from([("thread".into(), "999".into())])
        );
    }

    #[test]
    fn a_burst_is_written_while_edits_continue() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("drafts");
        database::open(&path).unwrap();
        let reader = Connection::open(path.with_extension("sqlite3")).unwrap();
        let (writer, _) = Writer::start(path, None).unwrap();
        let timeout = Instant::now() + Duration::from_secs(10);
        for edit in 0.. {
            writer.save(
                Changes::from([("thread".into(), edit.to_string().into())]),
                1,
            );
            let saved = reader
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM drafts WHERE key = ?1)",
                    ["thread"],
                    |row| row.get::<_, bool>(0),
                )
                .unwrap();
            if saved {
                return;
            }
            assert!(
                Instant::now() < timeout,
                "no draft was saved during continuous editing"
            );
            thread::sleep(Duration::from_millis(40));
        }
    }

    #[test]
    fn sustained_typing_reports_a_busy_store_and_the_latest_edit_can_be_retried() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("drafts");
        let (writer, _) = Writer::start(path.clone(), None).unwrap();
        let blocker = Connection::open(path.with_extension("sqlite3")).unwrap();
        blocker.execute_batch("BEGIN IMMEDIATE").unwrap();
        let timeout = Instant::now() + Duration::from_secs(10);
        let mut revision = 0;
        while !writer.failed() {
            assert!(
                Instant::now() < timeout,
                "the writer never reported the busy store"
            );
            revision += 1;
            writer.save(
                Changes::from([("thread".into(), revision.to_string().into())]),
                revision,
            );
            thread::sleep(Duration::from_millis(5));
        }
        assert!(!writer.saved(revision));
        drop(blocker);
        writer.flush().unwrap();
        assert!(writer.saved(revision));
        assert!(!writer.failed());
        assert_eq!(
            database::open(&path).unwrap().1["thread"],
            revision.to_string()
        );
    }

    #[test]
    fn commits_touch_only_changed_rows() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("drafts");
        let (connection, _) = database::open(&path).unwrap();
        connection
            .execute("INSERT INTO drafts VALUES ('untouched', 'old')", [])
            .unwrap();
        connection
            .execute_batch(
                "CREATE TRIGGER refuse_update BEFORE UPDATE ON drafts
            WHEN OLD.key = 'untouched' BEGIN SELECT RAISE(ABORT, 'untouched'); END;
            CREATE TRIGGER refuse_delete BEFORE DELETE ON drafts
            WHEN OLD.key = 'untouched' BEGIN SELECT RAISE(ABORT, 'untouched'); END;",
            )
            .unwrap();
        let (writer, _) = Writer::start(path.clone(), None).unwrap();
        writer.save(Changes::from([("thread".into(), "new".into())]), 1);
        writer.flush().unwrap();
        assert_eq!(database::open(&path).unwrap().1["untouched"], "old");
    }
}
