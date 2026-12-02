use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use avcode_events::{DelegationErrorCode, Seq, ThreadId, TurnId};
use avcode_mcp_bridge::{CAPABILITY_BYTES, wire};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

use super::super::process::{Harness, identity};
use super::super::{Message, Registration, Server, SocketPath, endpoint};
use super::scratch;

struct Fixture {
    server: Server,
    socket: PathBuf,
    _endpoint: SocketPath,
    _scratch: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let scratch = scratch();
        let (listener, endpoint) = endpoint::bind(None, Some(scratch.path())).unwrap();
        let directory = endpoint.directory();
        let server = Server::new(
            tokio::net::UnixListener::from_std(listener).unwrap(),
            directory.clone(),
            std::env::current_exe().unwrap(),
        );
        Self {
            server,
            socket: directory.join("mcp.sock"),
            _endpoint: endpoint,
            _scratch: scratch,
        }
    }

    fn register(&mut self, pid: u32) -> Registration {
        let thread = ThreadId::new("root");
        let registration = self.server.register(thread.clone()).unwrap();
        registration
            .process
            .send_replace(Harness::Spawned(identity(pid)));
        self.server.set_turn(&thread, Some(TurnId(Seq(1))));
        registration
    }

    fn run(self) -> (PathBuf, JoinHandle<()>) {
        let Self {
            server,
            socket,
            _endpoint,
            _scratch,
        } = self;
        let task = tokio::spawn(async move {
            let (_endpoint, _scratch) = (_endpoint, _scratch);
            let mut server = Some(server);
            loop {
                let message = Server::next(&mut server).await;
                let server = server.as_mut().unwrap();
                match message {
                    Message::Bind(capability, reply) => server.authenticate(capability, reply),
                    Message::Claim(candidate, peer, reply) => {
                        server.claim(&candidate, peer, reply);
                    }
                    Message::Release(id, _, reply) => {
                        server.release(id);
                        if let Some(reply) = reply {
                            let _ = reply.send(());
                        }
                    }
                    Message::Unregister(id) => server.unregister(id),
                    Message::Call(call) => {
                        let _ = call.reply.send(crate::tool_server::Reply {
                            answer: Err(crate::delegation::policy::error(
                                DelegationErrorCode::NoActiveTurn,
                            )),
                            delivery: None,
                        });
                    }
                    Message::Sweep(_) => {}
                }
            }
        });
        (socket, task)
    }
}

fn capability(registration: &Registration) -> [u8; CAPABILITY_BYTES] {
    fs::read(&registration.path)
        .unwrap()
        .try_into()
        .unwrap_or_else(|_| panic!("unexpected registration length"))
}

async fn present(socket: &Path, capability: &[u8; CAPABILITY_BYTES]) -> UnixStream {
    let mut stream = UnixStream::connect(socket).await.unwrap();
    assert_eq!(stream.read_u8().await.unwrap(), wire::HANDSHAKE_READY);
    stream.write_all(capability).await.unwrap();
    stream
}

#[tokio::test]
async fn a_second_claim_and_old_or_revoked_capabilities_are_refused() {
    let mut fixture = Fixture::new();
    let registration = fixture.register(std::process::id());
    let other = fixture.register(std::process::id());
    let old = capability(&registration);
    assert!(old != capability(&other));
    let mode = std::os::unix::fs::MetadataExt::mode(&fs::metadata(&registration.path).unwrap());
    assert_eq!(mode & 0o777, 0o600);
    let (socket, task) = fixture.run();

    let mut first = present(&socket, &old).await;
    assert_eq!(first.read_u8().await.unwrap(), wire::HANDSHAKE_OK);
    assert!(!registration.path.exists());
    assert!(present(&socket, &old).await.read_u8().await.is_err());
    first
        .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n")
        .await
        .unwrap();
    let mut first = BufReader::new(first);
    let mut pong = String::new();
    first.read_line(&mut pong).await.unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&pong).unwrap()["id"],
        1
    );
    first.get_mut().shutdown().await.unwrap();
    assert_eq!(first.read(&mut [0]).await.unwrap(), 0);

    let fresh = capability(&registration);
    assert!(old != fresh);
    assert!(present(&socket, &old).await.read_u8().await.is_err());
    let mut next = present(&socket, &fresh).await;
    assert_eq!(next.read_u8().await.unwrap(), wire::HANDSHAKE_OK);
    let path = registration.path.clone();
    drop(registration);
    assert_eq!(next.read(&mut [0]).await.unwrap(), 0);
    assert!(!path.exists());
    assert!(present(&socket, &fresh).await.read_u8().await.is_err());
    task.abort();
}

#[tokio::test]
async fn a_bridge_that_closes_before_its_claim_leaves_the_registration_for_the_next_bridge() {
    let mut fixture = Fixture::new();
    let registration = fixture.register(std::process::id());
    let secret = capability(&registration);
    let socket = fixture.socket.clone();
    let (close, wait) = oneshot::channel();
    let bridge = tokio::spawn(async move {
        let stream = present(&socket, &secret).await;
        wait.await.unwrap();
        drop(stream);
    });
    let mut server = Some(fixture.server);
    let Message::Bind(bytes, reply) = Server::next(&mut server).await else {
        panic!("expected a bridge to present its capability");
    };
    server.as_ref().unwrap().authenticate(bytes, reply);
    let Message::Claim(candidate, peer, mut reply) = Server::next(&mut server).await else {
        panic!("expected a claim");
    };
    close.send(()).unwrap();
    bridge.await.unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(1), reply.closed())
        .await
        .unwrap();
    server.as_mut().unwrap().claim(&candidate, peer, reply);
    assert!(registration.path.exists());
    assert!(capability(&registration) == secret);

    fixture.server = server.unwrap();
    let (socket, task) = fixture.run();
    let mut next = present(&socket, &secret).await;
    assert_eq!(next.read_u8().await.unwrap(), wire::HANDSHAKE_OK);
    assert!(!registration.path.exists());
    task.abort();
}

#[tokio::test]
async fn a_valid_capability_without_a_verifiable_harness_is_refused() {
    let mut fixture = Fixture::new();
    // A missing harness identity must fail closed, even with the correct bytes.
    let registration = fixture.register(std::process::id());
    registration.process.send_replace(Harness::Spawned(None));
    let secret = capability(&registration);
    let (socket, task) = fixture.run();
    assert!(present(&socket, &secret).await.read_u8().await.is_err());
    task.abort();
}

#[tokio::test]
async fn a_valid_capability_from_outside_the_harness_tree_is_refused() {
    let mut other = tokio::process::Command::new("/bin/cat")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut fixture = Fixture::new();
    let registration = fixture.register(other.id().unwrap());
    assert!(matches!(
        *registration.process.borrow(),
        Harness::Spawned(Some(_))
    ));
    let secret = capability(&registration);
    let (socket, task) = fixture.run();
    assert!(present(&socket, &secret).await.read_u8().await.is_err());
    assert!(registration.path.exists());
    other.kill().await.unwrap();
    task.abort();
}

#[tokio::test(start_paused = true)]
async fn a_failed_accept_retries_while_a_bound_connection_still_calls_the_engine() {
    let mut fixture = Fixture::new();
    let registration = fixture.register(std::process::id());
    let secret = capability(&registration);
    let (faults, receiver) = mpsc::unbounded_channel();
    fixture.server.listener.faults = Some(receiver);
    let (socket, task) = fixture.run();
    let mut stream = BufReader::new(present(&socket, &secret).await);
    assert_eq!(stream.read_u8().await.unwrap(), wire::HANDSHAKE_OK);
    let (observed, wait) = oneshot::channel();
    faults
        .send((io::Error::from(io::ErrorKind::ConnectionAborted), observed))
        .unwrap();
    wait.await.unwrap();
    stream.get_mut().write_all(concat!(
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-11-25\"}}\n",
        "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n",
        "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"avcode_capabilities\"}}\n"
    ).as_bytes()).await.unwrap();
    let mut line = String::new();
    stream.read_line(&mut line).await.unwrap();
    line.clear();
    stream.read_line(&mut line).await.unwrap();
    assert_eq!(
        super::payload(&serde_json::from_str::<serde_json::Value>(&line).unwrap()["result"])["code"],
        "no_active_turn"
    );
    tokio::time::advance(std::time::Duration::from_millis(10)).await;
    assert!(
        present(&socket, &[0; CAPABILITY_BYTES])
            .await
            .read_u8()
            .await
            .is_err()
    );
    task.abort();
}
