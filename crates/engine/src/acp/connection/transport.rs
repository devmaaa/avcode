//! The ACP stdout reader, idle queue and bounded writes.

use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use tokio::sync::{mpsc, watch};
use tokio::time::timeout;

use crate::harness_process::{Input, ProcessError, Reader};

use super::Frame;
use super::{Attachment, MAX_NOTICES, inactive_reply, protocol};

const WRITE_WAIT: Duration = Duration::from_secs(5);

pub(super) async fn read(
    mut reader: Reader,
    input: Input,
    mut attachments: mpsc::Receiver<Attachment>,
    failed: watch::Sender<Option<Arc<ProcessError>>>,
    late: crate::late_frames::Sender<Value>,
) {
    let mut active = None;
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
            line = reader.receive() => match line {
                Ok(line) => dispatch(&input, active.as_ref(), line, &mut notices, &late).await,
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
    let Ok(message) = serde_json::from_slice::<Value>(&line) else {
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
    let line = serde_json::to_vec(value).map_err(|error| ProcessError::Encode(error.into()))?;
    timeout(WRITE_WAIT, input.send_line(line))
        .await
        .map_err(|_| ProcessError::WriteTimeout)?
        .map_err(ProcessError::Write)
}
