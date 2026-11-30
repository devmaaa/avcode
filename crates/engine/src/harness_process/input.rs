//! Serializes writes to a harness. A cancelled write can be resumed by the
//! next one, so an interrupt never follows a partial line.

use std::io;
use std::sync::Arc;

use tokio::io::{AsyncWrite, AsyncWriteExt};
use tokio::process::ChildStdin;
use tokio::sync::Mutex;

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
    /// The line ending was written, so the harness might have read this line.
    pub(crate) line_sent: bool,
}

#[derive(Debug)]
struct Writer<W> {
    stdin: W,
    outgoing: Option<Outgoing>,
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
        })))
    }

    pub(crate) async fn send_line(&self, mut line: Vec<u8>) -> Result<(), WriteError> {
        let mut writer = self.0.lock().await;
        writer.flush().await.map_err(|source| WriteError {
            source,
            line_sent: false,
        })?;
        line.push(b'\n');
        writer.outgoing = Some(Outgoing { line, written: 0 });
        writer.flush().await.map_err(|source| WriteError {
            source,
            line_sent: writer
                .outgoing
                .as_ref()
                .is_some_and(|outgoing| outgoing.written == outgoing.line.len()),
        })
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
    async fn finishes_a_partially_written_frame_before_an_interrupt() {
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
        let expected = [prompt.as_slice(), b"\n", interrupt.as_slice(), b"\n"].concat();
        let mut rest = vec![0; expected.len() - prefix.len()];
        let (outcome, read) = tokio::join!(
            input.send_line(interrupt.to_vec()),
            peer.read_exact(&mut rest)
        );
        outcome.unwrap();
        read.unwrap();
        assert_eq!([prefix.as_slice(), &rest].concat(), expected);
    }
}
