//! Continuously drains stderr, retaining only the most recent 8 KiB.

use std::time::Duration;

use tokio::io::AsyncReadExt;
use tokio::process::ChildStderr;
use tokio::sync::watch;
use tokio::task::JoinHandle;

const LIMIT: usize = 8192;

#[derive(Debug)]
pub(super) struct Stderr {
    tail: watch::Receiver<Vec<u8>>,
    task: JoinHandle<()>,
}

pub(crate) struct ErrorTail(Vec<u8>);

impl std::fmt::Debug for ErrorTail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ErrorTail")
            .field("bytes", &self.0.len())
            .finish()
    }
}

impl ErrorTail {
    pub(super) fn len(&self) -> usize {
        self.0.len()
    }

    pub(super) fn launch_failure(&self) -> Option<avcode_discovery::LaunchFailure> {
        avcode_discovery::LaunchFailure::from_output(&self.0)
    }

    pub(crate) fn text(&self) -> std::borrow::Cow<'_, str> {
        String::from_utf8_lossy(&self.0)
    }
}

impl Stderr {
    pub(super) fn new(stderr: ChildStderr) -> Self {
        let (tail, receiver) = watch::channel(Vec::new());
        Self {
            tail: receiver,
            task: tokio::spawn(drain(stderr, tail)),
        }
    }

    #[cfg(test)]
    pub(super) async fn wait_for_tail(&mut self, suffix: &[u8]) {
        let _ = self.tail.wait_for(|tail| tail.ends_with(suffix)).await;
    }

    pub(super) async fn finish(&mut self, wait: Duration) -> ErrorTail {
        let _ = tokio::time::timeout(wait, &mut self.task).await;
        ErrorTail(self.tail.borrow().clone())
    }
}

impl Drop for Stderr {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn drain(mut stderr: ChildStderr, tail: watch::Sender<Vec<u8>>) {
    let mut buffer = [0; 1024];
    while let Ok(length) = stderr.read(&mut buffer).await {
        if length == 0 {
            break;
        }
        tail.send_modify(|tail| {
            let overflow = (tail.len() + length).saturating_sub(LIMIT);
            tail.drain(..overflow);
            tail.extend_from_slice(&buffer[..length]);
        });
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::process::Stdio;

    use super::*;

    #[tokio::test]
    async fn tail_is_drained_through_eof_and_keeps_only_the_last_eight_kibibytes() {
        let mut child = tokio::process::Command::new("/bin/sh")
            .args(["-c", "printf '%09000d\\nfinal line\\n' 0 >&2"])
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stderr = Stderr::new(child.stderr.take().unwrap());
        let tail = stderr.finish(Duration::from_secs(5)).await;
        assert!(child.wait().await.unwrap().success());
        assert_eq!(tail.text().len(), LIMIT);
        assert!(tail.text().ends_with("final line\n"));
    }
}
