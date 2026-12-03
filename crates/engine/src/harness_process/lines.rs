//! Bounded, cancellation-safe NDJSON framing for stdout.

use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};

use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader, ReadBuf};
use tokio::process::ChildStdout;

use super::ProcessError;

pub(super) const MAX_LINE: usize = 1024 * 1024;

#[derive(Debug)]
pub(crate) struct Lines<R> {
    reader: BufReader<R>,
    line: Vec<u8>,
}

impl<R: AsyncRead + Unpin> Lines<R> {
    pub(crate) fn new(reader: R) -> Self {
        Self {
            reader: BufReader::with_capacity(8192, reader),
            line: Vec::new(),
        }
    }

    pub(crate) async fn next(&mut self) -> Result<Option<Vec<u8>>, ProcessError> {
        loop {
            let buffer = self.reader.fill_buf().await.map_err(ProcessError::Read)?;
            if buffer.is_empty() {
                self.discard_partial();
                return Ok(None);
            }
            let newline = buffer.iter().position(|byte| *byte == b'\n');
            let length = newline.unwrap_or(buffer.len());
            append(&mut self.line, &buffer[..length])?;
            self.reader.consume(length + usize::from(newline.is_some()));
            if newline.is_some() {
                return Ok(Some(std::mem::take(&mut self.line)));
            }
        }
    }

    pub(super) fn discard_partial(&mut self) {
        if !self.line.is_empty() {
            log::debug!(
                "dropped incomplete harness stdout line: {} bytes",
                self.line.len()
            );
            self.line.clear();
        }
    }
}

impl Lines<Stdout> {
    pub(super) async fn read_waiting(&mut self) -> Result<Option<Vec<u8>>, ProcessError> {
        self.reader.get_mut().direct = true;
        let result = self.next().await;
        self.reader.get_mut().direct = false;
        result
    }
}

#[derive(Debug)]
pub(super) struct Stdout {
    pipe: ChildStdout,
    direct: bool,
}

impl Stdout {
    pub(super) fn new(pipe: ChildStdout) -> Self {
        Self {
            pipe,
            direct: false,
        }
    }
}

impl AsyncRead for Stdout {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if self.direct {
            // Tokio's child pipe is nonblocking. Read the kernel buffer even
            // when the reactor has yet to publish its readiness.
            #[cfg(unix)]
            return Poll::Ready(
                rustix::io::read(&self.pipe, buffer.initialize_unfilled())
                    .map(|n| buffer.advance(n))
                    .map_err(io::Error::from),
            );
            #[cfg(not(unix))]
            return Poll::Ready(Err(io::ErrorKind::WouldBlock.into()));
        }
        Pin::new(&mut self.pipe).poll_read(cx, buffer)
    }
}

fn append(line: &mut Vec<u8>, bytes: &[u8]) -> Result<(), ProcessError> {
    if line.len() + bytes.len() > MAX_LINE {
        return Err(ProcessError::LineLimit);
    }
    line.extend_from_slice(bytes);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn complete_lines_are_accepted_at_the_limit_and_partial_lines_are_discarded() {
        for length in [MAX_LINE - 1, MAX_LINE, MAX_LINE + 1] {
            for terminated in [false, true] {
                let mut input = vec![b'x'; length];
                if terminated {
                    input.push(b'\n');
                }
                let mut lines = Lines::new(input.as_slice());
                match (length > MAX_LINE, terminated) {
                    (true, _) => {
                        assert!(matches!(lines.next().await, Err(ProcessError::LineLimit)));
                    }
                    (false, true) => assert_eq!(lines.next().await.unwrap().unwrap().len(), length),
                    (false, false) => assert!(lines.next().await.unwrap().is_none()),
                }
            }
        }
    }
}
