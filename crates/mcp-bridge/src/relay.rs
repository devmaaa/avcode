//! Stdio and the Unix socket carry identical frames after the private handshake.

use std::io;
use std::path::PathBuf;
use std::time::Duration;

use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::sync::mpsc;

use crate::{CAPABILITY_BYTES, REGISTRATION_ENV, wire};
use wire::Frame;

mod ticket;

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(6);

struct PendingCall {
    id: Value,
    cancel: bool,
}

pub(super) fn run() {
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build()
    else {
        return;
    };
    runtime.block_on(serve());
    // Tokio's stdin can be blocked waiting for the harness to close its pipe.
    runtime.shutdown_background();
}

async fn serve() {
    let mut output = tokio::io::stdout();
    let (sender, mut inbound) = mpsc::channel(1);
    let input = tokio::spawn(async move {
        let mut stdin = BufReader::new(tokio::io::stdin());
        let mut reader = wire::Reader::default();
        while let Ok(Some(frame)) = reader.read(&mut stdin).await {
            if sender.send(frame).await.is_err() {
                break;
            }
        }
    });
    let mut pending = Vec::new();
    match tokio::time::timeout(HANDSHAKE_TIMEOUT, connect()).await {
        Ok(Ok(Some(socket))) => {
            let _ = relay(socket, &mut inbound, &mut output, &mut pending).await;
        }
        Ok(Ok(None)) => {
            capacity_reply(&mut inbound, &mut output).await;
            input.abort();
            return;
        }
        _ => {}
    }
    for call in pending {
        if wire::write(&mut output, &unavailable(call.id, call.cancel))
            .await
            .is_err()
        {
            input.abort();
            return;
        }
    }
    while let Some(frame) = inbound.recv().await {
        if let Some(reply) = offline(&frame)
            && wire::write(&mut output, &reply).await.is_err()
        {
            break;
        }
    }
    input.abort();
}

async fn connect() -> io::Result<Option<UnixStream>> {
    let registration = std::env::var_os(REGISTRATION_ENV).ok_or(io::ErrorKind::NotFound)?;
    let path = PathBuf::from(registration);
    let ticket = ticket::open(&path)?;
    let socket_path = path.with_file_name("mcp.sock");
    let mut socket = UnixStream::connect(socket_path).await?;
    match socket.read_u8().await? {
        wire::HANDSHAKE_READY => {}
        wire::HANDSHAKE_FULL => return Ok(None),
        _ => return Err(io::ErrorKind::PermissionDenied.into()),
    }
    if !socket
        .peer_cred()
        .is_ok_and(|peer| peer.uid() == rustix::process::geteuid().as_raw())
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let mut capability = ticket.read_when_ready(ticket::RENEWAL_LIMIT).await?;
    let sent = socket.write_all(&capability).await;
    capability.fill(0);
    sent?;
    if socket.read_u8().await? != wire::HANDSHAKE_OK {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(Some(socket))
}

async fn relay(
    socket: UnixStream,
    input: &mut mpsc::Receiver<Frame>,
    output: &mut tokio::io::Stdout,
    pending: &mut Vec<PendingCall>,
) -> io::Result<()> {
    let (incoming, mut outgoing) = socket.into_split();
    let mut incoming = BufReader::new(incoming);
    let mut reader = wire::Reader::default();
    loop {
        tokio::select! {
            frame = input.recv() => match frame {
                Some(Frame::Line(line)) => {
                    track_request(&line, pending);
                    outgoing.write_all(&line).await?;
                    outgoing.write_all(b"\n").await?;
                }
                Some(frame @ Frame::Oversized) => {
                    if let Err(reply) = frame.parse() {
                        wire::write(output, &reply).await?;
                    }
                }
                None => {
                    pending.clear();
                    outgoing.shutdown().await?;
                    let _ = tokio::time::timeout(
                        HANDSHAKE_TIMEOUT,
                        tokio::io::copy(&mut incoming, &mut tokio::io::sink()),
                    ).await;
                    return Ok(());
                }
            },
            frame = reader.read(&mut incoming) => match frame? {
                Some(Frame::Line(line)) => {
                    if let Some(id) = serde_json::from_slice::<Value>(&line).ok().and_then(|value| value.get("id").cloned()) {
                        pending.retain(|active| active.id != id);
                    }
                    output.write_all(&line).await?;
                    output.write_all(b"\n").await?;
                    output.flush().await?;
                }
                _ => return Ok(()),
            }
        }
    }
}

async fn capacity_reply(input: &mut mpsc::Receiver<Frame>, output: &mut tokio::io::Stdout) {
    while let Some(frame) = input.recv().await {
        if let Ok(request) = frame.parse()
            && request["method"].is_string()
            && let Some(id) = request.get("id")
        {
            let _ = wire::write(
                output,
                &wire::error(
                    id.clone(),
                    -32000,
                    "avcode's local tool server has too many connections.",
                ),
            )
            .await;
            return;
        }
    }
}

fn track_request(line: &[u8], pending: &mut Vec<PendingCall>) {
    let Ok(value) = serde_json::from_slice::<Value>(line) else {
        return;
    };
    if value["method"] == "notifications/cancelled" {
        pending.retain(|call| call.id != value["params"]["requestId"]);
    }
    if value["method"] == "tools/call"
        && pending.len() < 32
        && let Some(id) = value
            .get("id")
            .filter(|id| id.is_string() || id.is_i64() || id.is_u64())
        && !pending.iter().any(|call| &call.id == id)
    {
        pending.push(PendingCall {
            id: id.clone(),
            cancel: is_cancel(&value),
        });
    }
}

fn is_cancel(request: &Value) -> bool {
    request["params"]["name"] == "avcode_cancel"
}

fn unavailable(id: Value, cancel: bool) -> Value {
    wire::response(id, wire::engine_unavailable(cancel))
}

fn offline(frame: &Frame) -> Option<Value> {
    let request = match frame.parse() {
        Ok(value) => value,
        Err(error) => return Some(error),
    };
    let id = request.get("id")?.clone();
    let result = match request["method"].as_str()? {
        "initialize" => wire::initialize(
            request["params"]["protocolVersion"]
                .as_str()
                .unwrap_or_default(),
        ),
        "ping" => serde_json::json!({}),
        "tools/list" => serde_json::json!({"tools":[]}),
        "tools/call" => return Some(unavailable(id, is_cancel(&request))),
        _ => return Some(wire::error(id, -32601, "Method not found")),
    };
    Some(wire::response(id, result))
}
