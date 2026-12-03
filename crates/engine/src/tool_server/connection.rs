//! Reads a bound connection and withdraws unanswered calls when it closes.

use std::future::{Future, poll_fn};
use std::io;
use std::pin::Pin;
use std::task::Poll;
use std::time::Duration;

use avcode_events::{DelegationCall, DelegationErrorCode};
use avcode_mcp_bridge::{CAPABILITY_BYTES, wire};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::sync::{mpsc, oneshot};

use crate::delegation::policy::error;

use super::model_result;
use super::process::{Harness, Identity};
use super::protocol::{Action, Protocol};
use super::server::Message;
use super::session::Binding;
use super::{Call, Reply};

const MAX_CALLS: usize = 16;
const HANDSHAKE_LIMIT: Duration = Duration::from_secs(5);

pub(super) async fn serve(
    mut stream: UnixStream,
    sender: mpsc::UnboundedSender<Message>,
    peer: Option<Identity>,
) {
    let Ok(Ok(binding)) =
        tokio::time::timeout(HANDSHAKE_LIMIT, bind(&mut stream, &sender, peer)).await
    else {
        log_refused();
        return;
    };
    let mut connection = Connection {
        protocol: Protocol::default(),
        binding,
        sender,
        pending: Vec::new(),
    };
    let _ = connection.run(&mut stream).await;
    connection.pending.clear();
    connection.binding.release().await;
}

pub(super) fn log_refused() {
    log::warn!("avcode refused a local tool server connection");
}

async fn bind(
    stream: &mut UnixStream,
    sender: &mpsc::UnboundedSender<Message>,
    peer: Option<Identity>,
) -> io::Result<Binding> {
    stream.write_all(&[wire::HANDSHAKE_READY]).await?;
    let mut capability = [0; CAPABILITY_BYTES];
    stream.read_exact(&mut capability).await?;
    let binding = tokio::select! {
        biased;
        // The bridge sends no further bytes until the claim is acknowledged.
        read = stream.read_u8() => {
            read?;
            return Err(io::ErrorKind::InvalidData.into());
        }
        binding = claim(sender, peer, &mut capability) => binding?,
    };
    binding.remove_registration();
    stream.write_all(&[wire::HANDSHAKE_OK]).await?;
    Ok(binding)
}

async fn claim(
    sender: &mpsc::UnboundedSender<Message>,
    peer: Option<Identity>,
    capability: &mut [u8; CAPABILITY_BYTES],
) -> io::Result<Binding> {
    let (reply, answer) = oneshot::channel();
    let sent = sender.send(Message::Bind(*capability, reply));
    capability.fill(0);
    sent.map_err(|_| io::ErrorKind::BrokenPipe)?;
    let mut candidate = answer.await.map_err(|_| io::ErrorKind::PermissionDenied)?;
    candidate
        .process
        .wait_for(|process| *process != Harness::Starting)
        .await
        .map_err(|_| io::ErrorKind::PermissionDenied)?;
    let (reply, answer) = oneshot::channel();
    sender
        .send(Message::Claim(candidate, peer, reply))
        .map_err(|_| io::ErrorKind::BrokenPipe)?;
    answer
        .await
        .map_err(|_| io::ErrorKind::PermissionDenied.into())
}

struct Connection {
    protocol: Protocol,
    binding: Binding,
    sender: mpsc::UnboundedSender<Message>,
    pending: Vec<Pending>,
}

struct Pending {
    id: Value,
    answer: oneshot::Receiver<Reply>,
    progress: Option<Progress>,
}

struct Progress {
    token: Value,
    ready: oneshot::Receiver<()>,
}

impl Connection {
    async fn run(&mut self, stream: &mut UnixStream) -> io::Result<()> {
        let (input, mut output) = stream.split();
        let mut input = BufReader::new(input);
        let mut reader = wire::Reader::default();
        let mut process = self.binding.process.clone();
        loop {
            tokio::select! {
                biased;
                _ = process.changed() => return Ok(()),
                frame = reader.read(&mut input) => {
                    let Some(frame) = frame? else { return Ok(()) };
                    let action = self.protocol.frame(&frame);
                    self.action(action, &mut output).await?;
                }
                ready = answer(&mut self.pending), if !self.pending.is_empty() => {
                    wire::write(&mut output, &ready).await?;
                }
            }
        }
    }

    async fn action(
        &mut self,
        action: Action,
        output: &mut (impl AsyncWrite + Unpin),
    ) -> io::Result<()> {
        match action {
            Action::Reply(response) => wire::write(output, &response).await,
            Action::Call { id, call, progress } => self.submit(id, call, progress, output).await,
            Action::Cancel(id) => {
                self.pending.retain(|pending| pending.id != id);
                self.sweep();
                Ok(())
            }
            Action::Ignore => Ok(()),
        }
    }

    async fn submit(
        &mut self,
        id: Value,
        call: DelegationCall,
        progress: Option<Value>,
        output: &mut (impl AsyncWrite + Unpin),
    ) -> io::Result<()> {
        if self.pending.iter().any(|pending| pending.id == id) {
            return wire::write(output, &wire::error(id, -32600, "Request id in use")).await;
        }
        if self.pending.len() == MAX_CALLS {
            return wire::write(output, &wire::error(id, -32000, "Too many pending calls")).await;
        }
        let turn = *self.binding.turn.borrow();
        let Some(turn) = turn else {
            return wire::write(
                output,
                &wire::response(
                    id,
                    model_result::result(&Err(error(DelegationErrorCode::NoActiveTurn))),
                ),
            )
            .await;
        };
        let (reply, answer) = oneshot::channel();
        let (progress, update) = progress
            .filter(|_| matches!(call, DelegationCall::Delegate(_)))
            .map(|token| {
                let (update, ready) = oneshot::channel();
                (Some(Progress { token, ready }), Some(update))
            })
            .unwrap_or_default();
        let _ = self.sender.send(Message::Call(Call {
            thread: self.binding.thread.clone(),
            session: self.binding.process.clone(),
            turn,
            progress: update,
            call,
            reply,
        }));
        self.pending.push(Pending {
            id,
            answer,
            progress,
        });
        Ok(())
    }

    fn sweep(&self) {
        let _ = self
            .sender
            .send(Message::Sweep(self.binding.thread.clone()));
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        // Close the replies before Binding tells the engine to sweep them.
        self.pending.clear();
    }
}

async fn answer(pending: &mut Vec<Pending>) -> Value {
    let (index, result) = poll_fn(|cx| {
        for (index, pending) in pending.iter_mut().enumerate() {
            if let Some(progress) = &mut pending.progress
                && let Poll::Ready(ready) = Pin::new(&mut progress.ready).poll(cx)
            {
                let progress = pending.progress.take();
                if let (Ok(()), Some(progress)) = (ready, progress) {
                    return Poll::Ready((index, Err(progress.token)));
                }
            }
            if let Poll::Ready(result) = Pin::new(&mut pending.answer).poll(cx) {
                return Poll::Ready((index, Ok(result)));
            }
        }
        Poll::Pending
    })
    .await;
    let result = match result {
        Ok(result) => result,
        Err(token) => {
            return json!({"jsonrpc":"2.0","method":"notifications/progress","params":{
                "progressToken":token,"progress":1,"message":"avcode accepted the delegation request for processing."
            }});
        }
    };
    let id = pending.swap_remove(index).id;
    let result = match result {
        Ok(reply) => model_result::result_with_delivery(&reply.answer, reply.delivery),
        Err(_) => model_result::result(&Err(error(DelegationErrorCode::NoActiveTurn))),
    };
    wire::response(id, result)
}
