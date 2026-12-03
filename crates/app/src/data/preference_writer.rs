//! Writes the preferences file off the window's thread. Each change hands
//! over the whole encoded file; the writer keeps only the newest, writes in
//! the order changes were made (write, sync, rename), and answers flushes.
//! A failed write is reported once until a write succeeds again. Dropping
//! the writer never waits for it: a stuck disk cannot hold the window.
//!
//! A critical field (one that decides what runs: an installation pin, the
//! harness chosen for a folder) is pending while its intended value differs
//! from the value known to be on disk, counting a write already running:
//! returning a field to its saved value before its write starts leaves
//! nothing pending. The window is told when a write clears a field, so what
//! it shows follows the file. The writer's file operations never run under
//! the lock the window takes.

use std::collections::BTreeMap;
use std::future::Future;
use std::io;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};
use std::thread;

use crate::answer::{self, Answer, Reply};

/// Off-screen checks hold every preferences write here, as a stalled
/// volume would.
#[cfg(feature = "snapshots")]
pub(crate) static STALL: Mutex<()> = Mutex::new(());

/// A critical field as a change leaves it: its key, its value now, and
/// its value in the file as avcode opened it (on disk unless this session
/// has written it since).
pub(crate) struct Intended {
    pub(crate) key: String,
    pub(crate) value: String,
    pub(crate) opened: String,
}

/// A critical field this session changed.
#[derive(Debug)]
struct Field {
    /// Its value known to be on disk.
    disk: String,
    /// Its value in the write now running.
    writing: Option<String>,
    /// The value still to reach the disk, and the change that set it.
    pending: Option<(String, u64)>,
}

#[derive(Default)]
struct State {
    /// The newest encoded file not yet written.
    latest: Option<String>,
    /// Changes handed over, and how many of them are on disk.
    asked: u64,
    written: u64,
    waiters: Vec<(u64, Reply<io::Result<()>>)>,
    failing: bool,
    /// A failure not yet reported to the window.
    unreported: Option<String>,
    /// A pending critical field cleared since the window last looked.
    settled: bool,
    reporter: Option<Waker>,
    stop: bool,
    /// Quit without waiting: nothing not yet started is written.
    cancelled: bool,
    /// Each critical field this session changed, by key.
    fields: BTreeMap<String, Field>,
    /// The file this writer last put on disk: a queued file equal to it
    /// changes nothing and is dropped.
    disk: Option<String>,
    /// Why the last write failed, while it has not succeeded since.
    error: Option<String>,
}

impl State {
    /// Takes the newest file; each field given is pending unless its value
    /// is the one on disk and no running write changes it.
    fn hand_over(&mut self, text: String, fields: Vec<Intended>) {
        if self.cancelled {
            return;
        }
        self.latest = Some(text);
        self.asked += 1;
        for intended in fields {
            let field = self.fields.entry(intended.key).or_insert(Field {
                disk: intended.opened,
                writing: None,
                pending: None,
            });
            let differs = field.disk != intended.value
                || field
                    .writing
                    .as_ref()
                    .is_some_and(|writing| *writing != intended.value);
            field.pending = differs.then_some((intended.value, self.asked));
        }
    }

    /// The next write: the file, and the last change it covers. Each
    /// pending field's value is now being written. A file equal to the one
    /// on disk is not written: it ends at once as a success.
    fn begin(&mut self) -> Option<(String, u64)> {
        loop {
            let text = self.latest.take()?;
            let written = self.asked;
            if self.disk.as_ref() == Some(&text) {
                // Nothing left to write: the flushes it covers are answered.
                self.finish(written, Some(text));
                settle(self, &Ok(()));
                continue;
            }
            for field in self.fields.values_mut() {
                field.writing = field.pending.as_ref().map(|(value, _)| value.clone());
            }
            return Some((text, written));
        }
    }

    /// A write ended, with the file it put on disk or `None` when it
    /// failed (a failed write changed nothing). Every field is then
    /// compared again: it is pending only while its intended value is not
    /// the one on disk and no write covering it has landed.
    fn finish(&mut self, written: u64, saved: Option<String>) {
        self.written = written;
        let landed = saved.is_some();
        if saved.is_some() {
            self.disk = saved;
        }
        for field in self.fields.values_mut() {
            let writing = field.writing.take();
            if let (true, Some(value)) = (landed, writing) {
                field.disk = value;
            }
            if field
                .pending
                .as_ref()
                .is_some_and(|(value, asked)| *value == field.disk || (landed && *asked <= written))
            {
                field.pending = None;
                self.settled = true;
            }
        }
        if self.settled
            && let Some(reporter) = self.reporter.take()
        {
            reporter.wake();
        }
    }

    fn pending(&self) -> Vec<String> {
        self.fields
            .iter()
            .filter(|(_, field)| field.pending.is_some())
            .map(|(key, _)| key.clone())
            .collect()
    }

    /// Fields already right on disk that a write still running may
    /// replace with an earlier choice: pending until a later write lands.
    fn replaceable(&self) -> Vec<String> {
        self.fields
            .iter()
            .filter(|(_, field)| {
                field
                    .pending
                    .as_ref()
                    .is_some_and(|(value, _)| *value == field.disk)
            })
            .map(|(key, _)| key.clone())
            .collect()
    }
}

struct Shared {
    state: Mutex<State>,
    wake: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub(crate) struct PreferenceWriter(Arc<Shared>);

impl PreferenceWriter {
    pub(crate) fn start(path: PathBuf) -> io::Result<Self> {
        let shared = Arc::new(Shared {
            state: Mutex::default(),
            wake: Condvar::new(),
        });
        let worker = Arc::clone(&shared);
        // Detached: the window never joins it.
        thread::Builder::new()
            .name("preferences".into())
            .spawn(move || run(&path, &worker))?;
        Ok(Self(shared))
    }

    pub(crate) fn save(&self, text: String) {
        self.save_critical(text, Vec::new());
    }

    /// Hands over a file with critical `fields`: each is pending until a
    /// write puts its value on disk.
    pub(crate) fn save_critical(&self, text: String, fields: Vec<Intended>) {
        self.0.lock().hand_over(text, fields);
        self.0.wake.notify_all();
    }

    /// The keys of the critical fields not yet settled on disk.
    pub(crate) fn unsaved_critical(&self) -> Vec<String> {
        self.0.lock().pending()
    }

    /// The keys of the fields already right on disk that a running write
    /// may still replace.
    pub(crate) fn replaceable_critical(&self) -> Vec<String> {
        self.0.lock().replaceable()
    }

    /// Quit without waiting: what has not started is dropped, and the
    /// writer checks again before it touches the file. A write already
    /// running may still land; a value already on disk stays.
    pub(crate) fn cancel(&self) {
        let mut state = self.0.lock();
        state.cancelled = true;
        state.latest = None;
        for field in state.fields.values_mut() {
            field.pending = None;
        }
        self.0.wake.notify_all();
    }

    /// Why the last write failed, while it has not succeeded since.
    pub(crate) fn error(&self) -> Option<String> {
        self.0.lock().error.clone()
    }

    /// Answered once every change handed over so far is written or failed.
    pub(crate) fn ask_flush(&self) -> Answer<io::Result<()>> {
        let (reply, answer) = answer::channel();
        let mut state = self.0.lock();
        if state.written == state.asked && state.latest.is_none() {
            reply.send(if state.failing {
                Err(io::Error::other("the preferences could not be saved"))
            } else {
                Ok(())
            });
        } else {
            let asked = state.asked;
            state.waiters.push((asked, reply));
        }
        answer
    }

    /// What the window must hear: a failure, once until a write succeeds
    /// again, or a critical field that a write cleared; `None` when the
    /// writer stopped. Awaiting it holds no thread and schedules no timer.
    pub(crate) fn events(&self) -> Events {
        Events(Arc::clone(&self.0))
    }
}

impl Drop for PreferenceWriter {
    fn drop(&mut self) {
        self.0.lock().stop = true;
        self.0.wake.notify_all();
    }
}

/// What the writer tells the window.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Event {
    /// A write failed; told once until one succeeds again.
    Failure(String),
    /// A write cleared a pending critical field.
    Settled,
}

pub(crate) struct Events(Arc<Shared>);

impl Future for Events {
    type Output = Option<Event>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Event>> {
        let mut state = self.0.lock();
        if let Some(failure) = state.unreported.take() {
            return Poll::Ready(Some(Event::Failure(failure)));
        }
        if std::mem::take(&mut state.settled) {
            return Poll::Ready(Some(Event::Settled));
        }
        if state.stop {
            return Poll::Ready(None);
        }
        state.reporter = Some(cx.waker().clone());
        Poll::Pending
    }
}

fn run(path: &std::path::Path, shared: &Shared) {
    let mut state = shared.lock();
    loop {
        if let Some((text, written)) = state.begin() {
            drop(state);
            #[cfg(feature = "snapshots")]
            drop(STALL.lock().unwrap_or_else(PoisonError::into_inner));
            // Checked again after any wait, before the file is touched.
            if shared.lock().cancelled {
                state = shared.lock();
                continue;
            }
            let result = super::write_atomically(path, &text);
            state = shared.lock();
            state.finish(written, result.is_ok().then_some(text));
            settle(&mut state, &result);
            continue;
        }
        if state.stop {
            return;
        }
        state = shared
            .wake
            .wait(state)
            .unwrap_or_else(PoisonError::into_inner);
    }
}

/// Answers the flushes this write covers and reports a new failure.
fn settle(state: &mut State, result: &io::Result<()>) {
    state.error = result.as_ref().err().map(ToString::to_string);
    match result {
        Ok(()) => state.failing = false,
        Err(error) => {
            log::warn!("could not save application preferences: {error}");
            if !state.failing {
                state.failing = true;
                state.unreported = Some(error.to_string());
                if let Some(reporter) = state.reporter.take() {
                    reporter.wake();
                }
            }
        }
    }
    let written = state.written;
    let (done, waiting) = std::mem::take(&mut state.waiters)
        .into_iter()
        .partition(|(asked, _)| *asked <= written);
    state.waiters = waiting;
    for (_, reply) in done {
        reply.send(match result {
            Ok(()) => Ok(()),
            Err(error) => Err(io::Error::new(error.kind(), error.to_string())),
        });
    }
}

#[cfg(test)]
mod tests;
