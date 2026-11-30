//! Owns the lifetime of each private registration and its connection claim.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use avcode_events::{ThreadId, TurnId};
use avcode_mcp_bridge::CAPABILITY_BYTES;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use tempfile::{Builder, NamedTempFile, TempPath};
use tokio::sync::{mpsc, oneshot, watch};
use uuid::Uuid;

use super::process::Harness;
use super::server::Message;

pub(super) type Capability = [u8; CAPABILITY_BYTES];

pub(super) struct Session {
    pub thread: ThreadId,
    pub process: watch::Receiver<Harness>,
    pub turn: watch::Sender<Option<TurnId>>,
    pub claimed: bool,
    pub refused: bool,
    file: TempPath,
    digest: Capability,
}

impl Session {
    pub(super) fn new(
        directory: &Path,
        thread: ThreadId,
        process: watch::Receiver<Harness>,
    ) -> io::Result<Self> {
        let (file, digest) = issue(directory)?;
        let (turn, _) = watch::channel(None);
        Ok(Self {
            thread,
            process,
            turn,
            claimed: false,
            refused: false,
            file: file.into_temp_path(),
            digest,
        })
    }

    pub(super) fn path(&self) -> &Path {
        &self.file
    }

    pub(super) fn matches(&self, digest: &Capability) -> bool {
        bool::from(self.digest.ct_eq(digest))
    }

    pub(super) fn rotate(&mut self, directory: &Path) -> io::Result<()> {
        let (file, digest) = issue(directory)?;
        file.persist(self.path())?;
        self.digest = digest;
        self.claimed = false;
        Ok(())
    }
}

fn issue(directory: &Path) -> io::Result<(NamedTempFile, Capability)> {
    let mut capability = [0; CAPABILITY_BYTES];
    getrandom::fill(&mut capability)
        .map_err(|_| io::Error::other("could not issue local capability"))?;
    let mut file = Builder::new()
        .prefix("registration-")
        .tempfile_in(directory)?;
    file.write_all(&capability)?;
    Ok((file, digest(&capability)))
}

pub(super) fn digest(capability: &Capability) -> Capability {
    Sha256::digest(capability).into()
}

pub(super) struct Lease {
    id: Uuid,
    sender: mpsc::UnboundedSender<Message>,
}

impl Lease {
    pub(super) fn new(id: Uuid, sender: mpsc::UnboundedSender<Message>) -> Self {
        Self { id, sender }
    }

    pub(super) fn unregister(&self) {
        let _ = self.sender.send(Message::Unregister(self.id));
    }
}

pub(crate) struct Binding {
    pub thread: ThreadId,
    pub process: watch::Receiver<Harness>,
    pub turn: watch::Receiver<Option<TurnId>>,
    claim: Option<Lease>,
    registration: PathBuf,
}

impl Binding {
    pub(super) fn new(session: &Session, claim: Lease) -> Self {
        let mut process = session.process.clone();
        process.borrow_and_update();
        Self {
            thread: session.thread.clone(),
            process,
            turn: session.turn.subscribe(),
            claim: Some(claim),
            registration: session.path().to_owned(),
        }
    }

    pub(super) fn abandon_claim(mut self) {
        self.claim = None;
    }

    pub(super) fn remove_registration(&self) {
        if let Err(error) = fs::remove_file(&self.registration)
            && error.kind() != io::ErrorKind::NotFound
        {
            log::warn!("avcode could not remove a claimed local tool server registration");
        }
    }

    pub(super) async fn release(&mut self) {
        if let Some(lease) = self.claim.take() {
            let (reply, done) = oneshot::channel();
            let _ = lease
                .sender
                .send(Message::Release(lease.id, self.thread.clone(), Some(reply)));
            let _ = done.await;
        }
    }
}

impl Drop for Binding {
    fn drop(&mut self) {
        if let Some(lease) = self.claim.take() {
            let _ = lease
                .sender
                .send(Message::Release(lease.id, self.thread.clone(), None));
        }
    }
}
