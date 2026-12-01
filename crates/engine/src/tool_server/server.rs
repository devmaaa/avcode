//! The engine task owns the session bindings and supervises the connections.

use std::collections::HashMap;
use std::io::{self, Write};
use std::path::PathBuf;

use avcode_events::{ThreadId, TurnId};
use avcode_mcp_bridge::wire;
use sha2::{Digest, Sha256};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinSet;
use uuid::Uuid;

use super::accept::Listener;
use super::process::{self, Harness, Identity};
use super::session::{Binding, Capability, Lease, Session, digest};
use super::{Call, Registration, connection};

const EXTRA_HANDSHAKES: usize = 8;

pub(crate) struct Candidate {
    pub(super) id: Uuid,
    pub(super) digest: Capability,
    pub(super) process: watch::Receiver<Harness>,
}

pub(crate) enum Message {
    Bind(Capability, oneshot::Sender<Candidate>),
    Claim(Candidate, Option<Identity>, oneshot::Sender<Binding>),
    Call(Call),
    Sweep(ThreadId),
    Release(Uuid, ThreadId, Option<oneshot::Sender<()>>),
    Unregister(Uuid),
}

pub(crate) struct Server {
    pub(super) listener: Listener,
    directory: PathBuf,
    executable: PathBuf,
    sessions: HashMap<Uuid, Session>,
    sender: mpsc::UnboundedSender<Message>,
    inbox: mpsc::UnboundedReceiver<Message>,
    connections: JoinSet<()>,
}

impl Server {
    pub(super) fn new(listener: UnixListener, directory: PathBuf, executable: PathBuf) -> Self {
        let (sender, inbox) = mpsc::unbounded_channel();
        Self {
            listener: Listener::new(listener),
            directory,
            executable,
            sessions: HashMap::new(),
            sender,
            inbox,
            connections: JoinSet::new(),
        }
    }

    pub(crate) fn register(&mut self, thread: ThreadId) -> io::Result<Registration> {
        self.prune();
        let id = Uuid::new_v4();
        let (process, receiver) = watch::channel(Harness::Starting);
        let session = Session::new(&self.directory, thread, receiver)?;
        let registration = Registration {
            name: format!("avcode_{:024x}", Uuid::new_v4().as_u128() >> 32),
            executable: self.executable.clone(),
            path: session.path().to_owned(),
            process,
            close: Lease::new(id, self.sender.clone()),
        };
        self.sessions.insert(id, session);
        Ok(registration)
    }

    pub(crate) fn prune(&mut self) {
        self.sessions
            .retain(|_, session| session.process.has_changed().is_ok());
    }

    pub(crate) fn set_turn(&self, thread: &ThreadId, turn: Option<TurnId>) {
        for session in self
            .sessions
            .values()
            .filter(|session| &session.thread == thread)
        {
            session.turn.send_replace(turn);
        }
    }

    pub(crate) fn authenticate(
        &self,
        mut capability: Capability,
        answer: oneshot::Sender<Candidate>,
    ) {
        let digest = digest(&capability);
        capability.fill(0);
        let matched = self.sessions.iter().fold(None, |found, (id, session)| {
            if session.matches(&digest) {
                Some((id, session))
            } else {
                found
            }
        });
        if let Some((&id, session)) = matched {
            let _ = answer.send(Candidate {
                id,
                digest,
                process: session.process.clone(),
            });
        }
    }

    pub(crate) fn claim(
        &mut self,
        candidate: &Candidate,
        peer: Option<Identity>,
        answer: oneshot::Sender<Binding>,
    ) -> Option<ThreadId> {
        let session = self.sessions.get_mut(&candidate.id)?;
        if !session.matches(&candidate.digest)
            || session.process.has_changed().is_err()
            || answer.is_closed()
        {
            return None;
        }
        let harness = *session.process.borrow();
        if !process::belongs(peer, harness) {
            return (!std::mem::replace(&mut session.refused, true))
                .then(|| session.thread.clone());
        }
        if !session.claimed {
            let lease = Lease::new(candidate.id, self.sender.clone());
            match answer.send(Binding::new(session, lease)) {
                Ok(()) => session.claimed = true,
                Err(unclaimed) => unclaimed.abandon_claim(),
            }
        }
        None
    }

    pub(crate) fn release(&mut self, id: Uuid) {
        let Some(session) = self.sessions.get_mut(&id) else {
            return;
        };
        let closed = session.process.has_changed().is_err();
        if closed || session.rotate(&self.directory).is_err() {
            if !closed {
                log::warn!("avcode could not renew a local tool server registration");
            }
            self.unregister(id);
        }
    }

    pub(crate) fn unregister(&mut self, id: Uuid) {
        self.sessions.remove(&id);
    }

    pub(crate) async fn next(server: &mut Option<Self>) -> Message {
        let Some(server) = server else {
            return std::future::pending().await;
        };
        loop {
            tokio::select! {
                biased;
                Some(message) = server.inbox.recv() => return message,
                _ = server.connections.join_next(), if !server.connections.is_empty() => {},
                incoming = server.listener.accept() => server.accept(incoming),
            }
        }
    }

    fn accept(&mut self, stream: UnixStream) {
        let Ok(peer) = stream.peer_cred() else {
            connection::log_refused();
            return;
        };
        if peer.uid() != rustix::process::geteuid().as_raw() {
            connection::log_refused();
            return;
        }
        let bound = self
            .sessions
            .values()
            .filter(|session| session.claimed)
            .count();
        if self.connections.len().saturating_sub(bound) >= EXTRA_HANDSHAKES {
            log::warn!("avcode's local tool server has too many connections");
            if let Ok(stream) = stream.into_std() {
                let _ = (&stream).write_all(&[wire::HANDSHAKE_FULL]);
            }
            return;
        }
        let peer = peer
            .pid()
            .and_then(|pid| u32::try_from(pid).ok())
            .and_then(process::identity);
        self.connections
            .spawn(connection::serve(stream, self.sender.clone(), peer));
    }
}

pub(crate) fn request_id(turn: TurnId, args: &avcode_events::Delegate) -> String {
    let mut hash = Sha256::new();
    hash.update(turn.0.0.to_le_bytes());
    if let Ok(encoded) = serde_json::to_vec(args) {
        hash.update(encoded);
    }
    format!("{:x}", hash.finalize())
}
