//! The ACP stdout reader, idle queue and bounded writes.

use std::sync::Arc;

use serde_json::Value;
use tokio::sync::{mpsc, watch};

use crate::harness_process::{Input, ProcessError, Reader};

use super::Frame;
use super::{Attachment, MAX_NOTICES, WRITE_WAIT, inactive_reply, protocol};

pub(super) async fn read(
    mut reader: Reader,
    input: Input,
    mut attachments: mpsc::Receiver<Attachment>,
    failed: watch::Sender<Option<Arc<ProcessError>>>,
    late: crate::late_frames::Sender<Value>,
) {
    let mut active: Option<mpsc::Sender<Vec<u8>>> = None;
    let mut notices = 0;
    loop {
        let result = tokio::select! {
            biased;
            attachment = attachments.recv() => {
                let Some((sender, ready)) = attachment else { return };
                active = Some(sender);
                let _ = ready.send(());
                continue;
            }
            line = async {
                if active.as_ref().is_none_or(mpsc::Sender::is_closed) {
                    reader.while_routing(late.ready()).await;
                }
                reader.receive().await
            } => match line {
                Ok(line) => reader.while_routing(dispatch(&input, active.as_ref(), line, &mut notices, &late)).await,
                Err(error) => Err(error),
            }
        };
        if let Err(error) = result {
            if let ProcessError::Exit { stderr, .. } = &error {
                log::debug!(
                    "ACP harness exited with {} bytes of retained stderr",
                    stderr.text().len()
                );
            } else {
                reader.stop().await;
            }
            failed.send_replace(Some(Arc::new(error)));
            return;
        }
    }
}

async fn dispatch(
    input: &Input,
    active: Option<&mpsc::Sender<Vec<u8>>>,
    line: Vec<u8>,
    notices: &mut usize,
    late: &crate::late_frames::Sender<Value>,
) -> Result<(), ProcessError> {
    let line = match active {
        Some(sender) => match sender.send(line).await {
            Ok(()) => return Ok(()),
            Err(closed) => closed.0,
        },
        None => line,
    };
    let Ok(message) = crate::permission_contract::decode(&line) else {
        return Ok(());
    };
    match protocol::frame(&message) {
        Some(Frame::Request { id, method, .. }) => {
            if matches!(method, protocol::PERMISSION | protocol::ELICITATION)
                && late.try_offer(message.clone())
            {
                Ok(())
            } else {
                send(input, &inactive_reply(&id, method)).await
            }
        }
        Some(Frame::UnsupportedRequestId(id)) => {
            send(input, &protocol::unsupported_request_id(id)).await
        }
        Some(Frame::Notification {
            method: protocol::UPDATE | protocol::WITHDRAW,
            ..
        }) => {
            late.offer(message);
            Ok(())
        }
        Some(Frame::Response { .. }) if *notices < MAX_NOTICES => {
            *notices += 1;
            log::debug!("ACP: discarded a response without a pending request");
            Ok(())
        }
        None => {
            if let Some(reply) = protocol::invalid_callback(&message) {
                send(input, &reply).await?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

pub(super) async fn send(input: &Input, value: &Value) -> Result<(), ProcessError> {
    input.send_json(value, WRITE_WAIT).await
}
