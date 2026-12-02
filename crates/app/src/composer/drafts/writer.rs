//! One background writer commits changed draft rows on a fixed cadence.

use std::{
    collections::BTreeMap,
    io,
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, Sender},
    },
    time::{Duration, Instant},
};

use gpui_kit::SharedString;
use rusqlite::Connection;

use super::database;

const DEBOUNCE: Duration = Duration::from_millis(300);
pub(super) type Changes = BTreeMap<String, SharedString>;

#[derive(Clone)]
pub(super) struct Writer {
    send: Sender<Message>,
    queued: Arc<Mutex<Changes>>,
}

enum Message {
    Save,
    Flush(Sender<io::Result<()>>),
}

impl Writer {
    pub(super) fn start(connection: Connection) -> io::Result<Self> {
        let (send, receive) = mpsc::channel();
        let queued = Arc::new(Mutex::new(Changes::new()));
        let inbox = queued.clone();
        std::thread::Builder::new()
            .name("composer-drafts".into())
            .spawn(move || run(connection, &receive, &inbox))?;
        Ok(Self { send, queued })
    }

    pub(super) fn save(&self, changes: Changes) {
        let mut queued = self
            .queued
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let wake = queued.is_empty();
        queued.extend(changes);
        if wake && self.send.send(Message::Save).is_err() {
            log::warn!("The composer drafts writer is unavailable");
        }
    }

    pub(super) fn flush(&self) -> io::Result<()> {
        let (send, receive) = mpsc::channel();
        self.send
            .send(Message::Flush(send))
            .map_err(|_| unavailable())?;
        receive.recv().map_err(|_| unavailable())?
    }
}

fn unavailable() -> io::Error {
    io::Error::new(
        io::ErrorKind::BrokenPipe,
        "the composer drafts writer is unavailable",
    )
}

fn run(mut connection: Connection, messages: &Receiver<Message>, queued: &Mutex<Changes>) {
    let mut pending = Changes::new();
    while let Ok(message) = messages.recv() {
        let flush = next_flush(message, messages);
        pending.append(
            &mut queued
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        let result = if pending.is_empty() {
            Ok(())
        } else {
            database::write(&mut connection, &pending).map_err(io::Error::other)
        };
        match &result {
            Ok(()) => pending.clear(),
            Err(error) => log::warn!("Could not save composer drafts: {error}"),
        }
        if let Some(ack) = flush {
            let _ = ack.send(result);
        }
    }
}

fn next_flush(message: Message, messages: &Receiver<Message>) -> Option<Sender<io::Result<()>>> {
    if let Message::Flush(ack) = message {
        return Some(ack);
    }
    let deadline = Instant::now() + DEBOUNCE;
    while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
        match messages.recv_timeout(remaining) {
            Ok(Message::Flush(ack)) => return Some(ack),
            Ok(Message::Save) => {}
            Err(_) => break,
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_write_is_reported_and_can_be_retried() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("drafts");
        let (connection, _) = database::open(&path).unwrap();
        let blocker = Connection::open(path.with_extension("sqlite3")).unwrap();
        blocker
            .execute_batch(
                "CREATE TRIGGER refuse BEFORE INSERT ON drafts
            BEGIN SELECT RAISE(ABORT, 'test fault'); END;",
            )
            .unwrap();
        let writer = Writer::start(connection).unwrap();
        writer.save(Changes::from([("thread".into(), "kept".into())]));
        assert!(writer.flush().is_err());
        blocker.execute("DROP TRIGGER refuse", []).unwrap();
        writer.flush().unwrap();
        assert_eq!(database::open(&path).unwrap().1["thread"], "kept");
    }

    #[test]
    fn a_missing_writer_cannot_acknowledge_a_flush() {
        let (send, receive) = mpsc::channel();
        drop(receive);
        let writer = Writer {
            send,
            queued: Default::default(),
        };
        assert_eq!(
            writer.flush().unwrap_err().kind(),
            io::ErrorKind::BrokenPipe
        );
    }

    #[test]
    fn repeated_edits_leave_one_pending_value_per_key_and_one_wake() {
        let (send, receive) = mpsc::channel();
        let writer = Writer {
            send,
            queued: Default::default(),
        };
        for i in 0..1_000 {
            writer.save(Changes::from([("thread".into(), i.to_string().into())]));
        }
        assert_eq!(receive.try_iter().count(), 1);
        assert_eq!(
            *writer.queued.lock().unwrap(),
            Changes::from([("thread".into(), "999".into())])
        );
    }

    #[test]
    fn a_burst_is_written_while_edits_continue() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("drafts");
        let (connection, _) = database::open(&path).unwrap();
        let reader = Connection::open(path.with_extension("sqlite3")).unwrap();
        let writer = Writer::start(connection).unwrap();
        for edit in 0..40 {
            writer.save(Changes::from([("thread".into(), edit.to_string().into())]));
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
            std::thread::sleep(Duration::from_millis(40));
        }
        panic!("the writer did not save during continuous editing");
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
        let writer = Writer::start(connection).unwrap();
        writer.save(Changes::from([("thread".into(), "new".into())]));
        writer.flush().unwrap();
        assert_eq!(database::open(&path).unwrap().1["untouched"], "old");
    }
}
