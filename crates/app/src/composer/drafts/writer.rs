//! A single background writer serializes atomic draft snapshots and flushes.

use std::{
    path::PathBuf,
    sync::mpsc::{self, Receiver, Sender},
    time::Duration,
};

use super::{Drafts, write};

const DEBOUNCE: Duration = Duration::from_millis(300);

#[derive(Clone)]
pub(super) struct Writer(Sender<Message>);

enum Message {
    Save(Drafts),
    Flush(Sender<()>),
}

impl Writer {
    pub(super) fn start(path: PathBuf) -> Option<Self> {
        let (send, receive) = mpsc::channel();
        match std::thread::Builder::new()
            .name("composer-drafts".into())
            .spawn(move || run(&path, &receive))
        {
            Ok(_) => Some(Self(send)),
            Err(error) => {
                log::warn!(
                    "Could not start the composer drafts writer: {:?}",
                    error.kind()
                );
                None
            }
        }
    }

    pub(super) fn save(&self, drafts: Drafts) {
        if self.0.send(Message::Save(drafts)).is_err() {
            log::warn!("The composer drafts writer is unavailable");
        }
    }

    pub(super) fn flush(&self) {
        let (send, receive) = mpsc::channel();
        if self.0.send(Message::Flush(send)).is_ok() {
            let _ = receive.recv();
        }
    }
}

#[derive(Default)]
struct Pending(Option<Drafts>);

impl Pending {
    fn apply(&mut self, message: Message) -> Option<Sender<()>> {
        match message {
            Message::Save(snapshot) => {
                self.0 = Some(snapshot);
                None
            }
            Message::Flush(sender) => Some(sender),
        }
    }

    fn write(&mut self, path: &std::path::Path) {
        if let Some(snapshot) = self.0.take()
            && let Err(error) = write(path, &snapshot)
        {
            log::warn!(
                "Could not save the composer drafts file: {:?}",
                error.kind()
            );
            self.0 = Some(snapshot);
        }
    }
}

fn run(path: &std::path::Path, messages: &Receiver<Message>) {
    let mut pending = Pending::default();
    while let Ok(message) = messages.recv() {
        let mut flush = pending.apply(message);
        while flush.is_none() {
            let Ok(message) = messages.recv_timeout(DEBOUNCE) else {
                break;
            };
            flush = pending.apply(message);
        }
        pending.write(path);
        if let Some(ack) = flush {
            let _ = ack.send(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latest_snapshot_before_each_flush_is_the_one_written() {
        let mut pending = Pending::default();
        for (before, after) in [("first", "second"), ("second", ""), ("", "third")] {
            for update in [before, after] {
                pending.apply(Message::Save(Drafts::from([(
                    "thread".into(),
                    update.into(),
                )])));
            }
            let (send, _receive) = mpsc::channel();
            assert!(pending.apply(Message::Flush(send)).is_some());
            assert_eq!(
                pending.0.take().expect("snapshot")["thread"].as_ref(),
                after
            );
        }
    }
}
