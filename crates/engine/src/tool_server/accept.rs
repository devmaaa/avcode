//! Keeps accept failures from blocking messages from existing connections.

#[cfg(test)]
use std::future::pending;
use std::io;
use std::time::Duration;

use tokio::net::{UnixListener, UnixStream};
use tokio::time::{Instant, sleep_until};

const FIRST_BACKOFF: Duration = Duration::from_millis(10);
const MAX_BACKOFF: Duration = Duration::from_secs(1);

pub(super) struct Listener {
    socket: UnixListener,
    delay: Duration,
    retry_at: Option<Instant>,
    #[cfg(test)]
    pub(super) faults: Option<tokio::sync::mpsc::UnboundedReceiver<TestFault>>,
}

impl Listener {
    pub(super) fn new(socket: UnixListener) -> Self {
        Self {
            socket,
            delay: FIRST_BACKOFF,
            retry_at: None,
            #[cfg(test)]
            faults: None,
        }
    }

    pub(super) async fn accept(&mut self) -> UnixStream {
        loop {
            if let Some(at) = self.retry_at {
                sleep_until(at).await;
            }
            match self.incoming().await {
                Ok(stream) => {
                    self.delay = FIRST_BACKOFF;
                    self.retry_at = None;
                    return stream;
                }
                Err(error) => {
                    log::warn!(
                        "avcode's local tool server could not accept a bridge ({:?})",
                        error.kind()
                    );
                    self.retry_at = Some(Instant::now() + self.delay);
                    self.delay = (self.delay * 2).min(MAX_BACKOFF);
                }
            }
        }
    }

    async fn incoming(&mut self) -> io::Result<UnixStream> {
        #[cfg(test)]
        if let Some(faults) = &mut self.faults {
            return tokio::select! {
            biased;
            error = fault(faults) => Err(error),
            stream = self.socket.accept() => stream.map(|(stream, _)| stream),
            };
        }
        self.socket.accept().await.map(|(stream, _)| stream)
    }
}

#[cfg(test)]
type TestFault = (io::Error, tokio::sync::oneshot::Sender<()>);

#[cfg(test)]
async fn fault(faults: &mut tokio::sync::mpsc::UnboundedReceiver<TestFault>) -> io::Error {
    if let Some((error, observed)) = faults.recv().await {
        let _ = observed.send(());
        return error;
    }
    pending().await
}
