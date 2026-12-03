//! Reads prepared pages from a committed SQLite snapshot while the writer backfills.

use std::path::PathBuf;

use avcode_events::{EngineEvent, ReplayPage, RequestId, Seq, ThreadId};
use avcode_storage::Store;
use tokio::sync::{mpsc, oneshot};

use crate::event_delivery::EventSender;
use crate::thread_log::LogError;

#[derive(Debug)]
pub(crate) struct ReplayReader(mpsc::Sender<Read>);

struct Read {
    thread: ThreadId,
    after: Option<Seq>,
    range: ReplayPage,
    request: Option<RequestId>,
    reply: oneshot::Sender<Result<(), LogError>>,
}

impl ReplayReader {
    pub(crate) fn start(path: PathBuf, events: EventSender) -> std::io::Result<Self> {
        let (send, mut receive) = mpsc::channel::<Read>(1);
        std::thread::Builder::new()
            .name("avcode-replay-reader".into())
            .spawn(move || {
                let mut reader = None;
                while let Some(read) = receive.blocking_recv() {
                    let result = (|| {
                        if reader.is_none() {
                            reader = Some(Store::open_read_only(&path)?);
                        }
                        let store = reader.as_ref().ok_or_else(unavailable)?;
                        let page = store.read_page(&read.thread, read.after, read.range)?;
                        events.publish_from_writer(EngineEvent::ThreadReplayPage {
                            thread: read.thread,
                            request: read.request,
                            page,
                        });
                        Ok(())
                    })();
                    let _ = read.reply.send(result);
                }
            })?;
        Ok(Self(send))
    }

    pub(crate) async fn replay(
        &self,
        thread: &ThreadId,
        after: Option<Seq>,
        range: ReplayPage,
        request: Option<RequestId>,
    ) -> Result<(), LogError> {
        let (reply, result) = oneshot::channel();
        self.0
            .send(Read {
                thread: thread.clone(),
                after,
                range,
                request,
                reply,
            })
            .await
            .map_err(|_| unavailable())?;
        result.await.map_err(|_| unavailable())?
    }
}

fn unavailable() -> LogError {
    LogError::new("the replay reader closed")
}
