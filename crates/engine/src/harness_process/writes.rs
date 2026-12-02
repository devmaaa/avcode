//! A bounded, ordered stdin queue lets a live exchange keep reading while
//! the harness is still taking an answer or a control write.

use std::io;
use std::time::Duration;

use serde_json::Value;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use super::{Input, ProcessError, WriteError};
use crate::driver::output_budget::OutputBudget;

const PENDING_WRITES: usize = 128;

pub(crate) struct Writes {
    queue: Option<mpsc::Sender<Value>>,
    task: Option<JoinHandle<Result<(), ProcessError>>>,
}

impl Writes {
    pub(crate) fn new(input: Input, deadline: Duration, budget: Option<OutputBudget>) -> Self {
        let (queue, mut pending) = mpsc::channel(PENDING_WRITES);
        let task = tokio::spawn(async move {
            while let Some(message) = pending.recv().await {
                input
                    .send_json_while_reading(&message, deadline, budget.as_ref())
                    .await?;
            }
            Ok(())
        });
        Self {
            queue: Some(queue),
            task: Some(task),
        }
    }

    pub(crate) fn send(&self, message: Value) -> Result<(), ProcessError> {
        let queue = self
            .queue
            .as_ref()
            .ok_or_else(|| write_error(io::ErrorKind::BrokenPipe))?;
        queue.try_send(message).map_err(|error| {
            write_error(match error {
                mpsc::error::TrySendError::Full(_) => io::ErrorKind::WouldBlock,
                mpsc::error::TrySendError::Closed(_) => io::ErrorKind::BrokenPipe,
            })
        })
    }

    /// The running exchange selects this alongside output and commands.
    pub(crate) async fn ended(&mut self) -> Result<(), ProcessError> {
        let Some(task) = self.task.as_mut() else {
            return Ok(());
        };
        let result = task.await;
        self.task = None;
        result.map_err(|_| write_error(io::ErrorKind::BrokenPipe))?
    }

    pub(crate) async fn finish(&mut self) -> Result<(), ProcessError> {
        self.queue = None;
        self.ended().await
    }
}

impl Drop for Writes {
    fn drop(&mut self) {
        if let Some(task) = &self.task {
            task.abort();
        }
    }
}

fn write_error(kind: io::ErrorKind) -> ProcessError {
    ProcessError::Write(WriteError {
        source: kind.into(),
        may_have_written: false,
    })
}
