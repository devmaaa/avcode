//! Writes the preferences file off the window's thread. Each change hands
//! over the whole encoded file; the writer keeps only the newest, writes in
//! the order changes were made (write, sync, rename), and answers flushes.
//! A failed write is reported once until a write succeeds again. Dropping
//! the writer never waits for it: a stuck disk cannot hold the window.
//!
//! A critical change (one that decides what runs: an installation pin, the
//! harness chosen for a folder) is pending until written, and the window
//! shows it as saving, saved, or not saved with the reason. The writer's
//! file operations never run under the lock the window takes.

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
    reporter: Option<Waker>,
    stop: bool,
    /// The newest critical change handed over, by number and name.
    critical: Option<(u64, &'static str)>,
    /// The highest change number written successfully.
    committed: u64,
    /// Why the last write failed, while it has not succeeded since.
    error: Option<String>,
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
        self.hand_over(text, None);
    }

    /// Hands over a change that decides what runs, named for the person.
    pub(crate) fn save_critical(&self, text: String, what: &'static str) {
        self.hand_over(text, Some(what));
    }

    fn hand_over(&self, text: String, critical: Option<&'static str>) {
        let mut state = self.0.lock();
        state.latest = Some(text);
        state.asked += 1;
        if let Some(what) = critical {
            state.critical = Some((state.asked, what));
        }
        self.0.wake.notify_all();
    }

    /// The critical change not yet written, if any.
    pub(crate) fn unsaved_critical(&self) -> Option<&'static str> {
        let state = self.0.lock();
        state
            .critical
            .filter(|(asked, _)| *asked > state.committed)
            .map(|(_, what)| what)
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

    /// The next failure not yet reported, once; `None` when the writer
    /// stopped. Awaiting it holds no thread and schedules no timer.
    pub(crate) fn failures(&self) -> Failures {
        Failures(Arc::clone(&self.0))
    }
}

impl Drop for PreferenceWriter {
    fn drop(&mut self) {
        self.0.lock().stop = true;
        self.0.wake.notify_all();
    }
}

pub(crate) struct Failures(Arc<Shared>);

impl Future for Failures {
    type Output = Option<String>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<String>> {
        let mut state = self.0.lock();
        if let Some(failure) = state.unreported.take() {
            return Poll::Ready(Some(failure));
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
        if let Some(text) = state.latest.take() {
            let written = state.asked;
            drop(state);
            #[cfg(feature = "snapshots")]
            drop(STALL.lock().unwrap_or_else(PoisonError::into_inner));
            let result = super::write_atomically(path, &text);
            state = shared.lock();
            state.written = written;
            if result.is_ok() {
                state.committed = written;
            }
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
mod tests {
    use super::*;

    #[test]
    fn the_newest_value_is_written_and_a_flush_waits_for_it() -> io::Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("preferences");
        let writer = PreferenceWriter::start(path.clone())?;
        for value in 0..200 {
            writer.save(format!("value {value}"));
        }
        writer.ask_flush().wait().unwrap()?;
        assert_eq!(std::fs::read_to_string(&path)?, "value 199");
        writer.save("after the flush".into());
        writer.ask_flush().wait().unwrap()?;
        assert_eq!(std::fs::read_to_string(&path)?, "after the flush");
        Ok(())
    }

    #[test]
    fn a_failure_is_reported_once_until_a_write_succeeds() -> io::Result<()> {
        let directory = tempfile::tempdir()?;
        let folder = directory.path().join("missing");
        let writer = PreferenceWriter::start(folder.join("preferences"))?;
        let mut failures = writer.failures();
        let waker = Waker::noop();
        let mut cx = Context::from_waker(waker);
        for value in 0..3 {
            writer.save(format!("value {value}"));
            assert!(writer.ask_flush().wait().unwrap().is_err());
        }
        assert!(matches!(
            Pin::new(&mut failures).poll(&mut cx),
            Poll::Ready(Some(_))
        ));
        assert!(
            Pin::new(&mut failures).poll(&mut cx).is_pending(),
            "told once"
        );
        std::fs::create_dir(&folder)?;
        writer.save("written".into());
        writer.ask_flush().wait().unwrap()?;
        std::fs::remove_dir_all(&folder)?;
        writer.save("fails again".into());
        assert!(writer.ask_flush().wait().unwrap().is_err());
        assert!(
            matches!(Pin::new(&mut failures).poll(&mut cx), Poll::Ready(Some(_))),
            "a new failure after a success is told again"
        );
        Ok(())
    }

    #[test]
    fn a_critical_change_is_pending_until_written() -> io::Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("preferences");
        let writer = PreferenceWriter::start(path.clone())?;
        writer.save_critical("a pin".into(), "an installation pin");
        writer.ask_flush().wait().unwrap()?;
        assert_eq!(
            writer.unsaved_critical(),
            None,
            "written: no longer pending"
        );
        assert_eq!(writer.error(), None);
        assert!(!path.with_extension("pending").exists(), "no marker file");
        Ok(())
    }

    #[test]
    fn a_failed_critical_change_stays_pending() -> io::Result<()> {
        let directory = tempfile::tempdir()?;
        let writer = PreferenceWriter::start(directory.path().join("gone").join("preferences"))?;
        writer.save_critical("a pin".into(), "an installation pin");
        assert!(writer.ask_flush().wait().unwrap().is_err());
        assert_eq!(writer.unsaved_critical(), Some("an installation pin"));
        assert!(writer.error().is_some(), "the reason is kept");
        Ok(())
    }

    #[test]
    fn dropping_the_writer_does_not_wait_for_it() -> io::Result<()> {
        let directory = tempfile::tempdir()?;
        let writer = PreferenceWriter::start(directory.path().join("preferences"))?;
        let started = std::time::Instant::now();
        writer.save("x".repeat(1024));
        drop(writer);
        assert!(started.elapsed() < std::time::Duration::from_millis(100));
        Ok(())
    }
}
