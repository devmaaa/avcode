//! Serializes writes to a harness. An incomplete write invalidates stdin.

use std::io;
use std::sync::Arc;

use tokio::io::{AsyncWrite, AsyncWriteExt};
use tokio::process::ChildStdin;
use tokio::sync::Mutex;

use super::ProcessError;
use crate::driver::output_budget::OutputBudget;

#[derive(Debug)]
pub(crate) struct Input<W = ChildStdin>(Arc<Mutex<Writer<W>>>);

impl<W> Clone for Input<W> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

#[derive(Debug)]
pub(crate) struct WriteError {
    pub(crate) source: io::Error,
    /// At least one byte was written, so delivery is uncertain.
    pub(crate) may_have_written: bool,
}

#[derive(Debug)]
struct Writer<W> {
    stdin: W,
    outgoing: Option<Outgoing>,
    unusable: bool,
}

#[derive(Debug)]
struct Outgoing {
    line: Vec<u8>,
    written: usize,
}

impl<W: AsyncWrite + Unpin> Input<W> {
    pub(super) fn new(stdin: W) -> Self {
        Self(Arc::new(Mutex::new(Writer {
            stdin,
            outgoing: None,
            unusable: false,
        })))
    }

    pub(crate) async fn send_json(
        &self,
        value: &serde_json::Value,
        deadline: std::time::Duration,
    ) -> Result<(), ProcessError> {
        self.send_json_while_reading(value, deadline, None).await
    }

    pub(crate) async fn send_json_while_reading(
        &self,
        value: &serde_json::Value,
        deadline: std::time::Duration,
        budget: Option<&OutputBudget>,
    ) -> Result<(), ProcessError> {
        let line = serde_json::to_vec(value).map_err(|error| ProcessError::Encode(error.into()))?;
        tokio::select! {
            biased;
            result = self.send_line(line) => result.map_err(ProcessError::Write),
            () = OutputBudget::after_silence(budget, deadline) => Err(ProcessError::WriteTimeout),
        }
    }

    pub(crate) async fn send_line(&self, mut line: Vec<u8>) -> Result<(), WriteError> {
        let mut writer = self.0.lock().await;
        let partial = writer.outgoing.take().is_some_and(|line| line.written > 0);
        writer.unusable |= partial;
        if writer.unusable {
            return Err(WriteError {
                source: io::ErrorKind::NotConnected.into(),
                may_have_written: false,
            });
        }
        line.push(b'\n');
        writer.outgoing = Some(Outgoing { line, written: 0 });
        if let Err(source) = writer.flush().await {
            let may_have_written = writer.outgoing.take().is_some_and(|line| line.written > 0);
            writer.unusable = true;
            return Err(WriteError {
                source,
                may_have_written,
            });
        }
        Ok(())
    }
}

impl<W: AsyncWrite + Unpin> Writer<W> {
    async fn flush(&mut self) -> io::Result<()> {
        if let Some(outgoing) = &mut self.outgoing {
            while outgoing.written < outgoing.line.len() {
                let count = self.stdin.write(&outgoing.line[outgoing.written..]).await?;
                if count == 0 {
                    return Err(io::ErrorKind::WriteZero.into());
                }
                outgoing.written += count;
            }
            self.stdin.flush().await?;
            self.outgoing = None;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::future::{Future, poll_fn};
    use std::task::Poll;
    use tokio::io::{AsyncReadExt, duplex};

    use super::*;

    #[tokio::test]
    async fn a_partial_write_is_uncertain_and_input_cannot_be_used_again() {
        let (writer, mut peer) = duplex(8);
        let input = Input::new(writer);
        let (result, ()) = tokio::join!(input.send_line(vec![b'x'; 32]), async {
            let mut prefix = [0; 8];
            peer.read_exact(&mut prefix).await.unwrap();
            drop(peer);
        });
        assert!(result.unwrap_err().may_have_written);
        let next = input.send_line(b"interrupt".to_vec()).await.unwrap_err();
        assert_eq!(next.source.kind(), io::ErrorKind::NotConnected);
    }

    #[tokio::test]
    async fn a_cancelled_partial_line_is_never_finished_by_an_interrupt() {
        let (writer, mut peer) = duplex(8);
        let input = Input::new(writer);
        let prompt = br#"{"method":"prompt","id":1}"#;
        let interrupt = br#"{"method":"interrupt","id":2}"#;
        {
            let pending = input.send_line(prompt.to_vec());
            tokio::pin!(pending);
            poll_fn(|cx| {
                assert!(pending.as_mut().poll(cx).is_pending());
                Poll::Ready(())
            })
            .await;
        }
        let mut prefix = [0; 8];
        peer.read_exact(&mut prefix).await.unwrap();
        assert_eq!(&prefix, &prompt[..prefix.len()]);
        let error = input.send_line(interrupt.to_vec()).await.unwrap_err();
        assert_eq!(error.source.kind(), io::ErrorKind::NotConnected);
        assert!(!error.may_have_written);
    }
}
