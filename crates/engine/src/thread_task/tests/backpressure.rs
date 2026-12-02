use crate::thread_log::{LogStore, MemoryLog, ThreadLog};
use avcode_events::{Seq, ThreadLogEntry};
use tokio::runtime::Handle;

use super::*;

const CHUNKS: usize = 200_000;

struct Burst {
    peak: Option<oneshot::Sender<(usize, usize)>>,
}

impl DriverSession for Burst {
    fn supported_permission_mode(&self, requested: PermissionMode) -> Option<PermissionMode> {
        Some(requested)
    }

    fn run_turn(
        &mut self,
        _: Prompt,
        turn: Turn,
    ) -> BoxFuture<'_, Result<StopReason, DriverError>> {
        let peak = self.peak.take().unwrap();
        Box::pin(async move {
            let budget = turn.output_budget().unwrap();
            for n in 0..CHUNKS {
                turn.output_ready().await;
                turn.emit(ThreadEvent::MessageChunk {
                    text: n.to_string(),
                });
            }
            peak.send(budget.peak()).unwrap();
            Ok(StopReason::Completed)
        })
    }
}

#[derive(Debug)]
struct SlowStore(Handle);

#[derive(Debug)]
struct SlowLog {
    clock: Handle,
    log: MemoryLog,
    chunks: usize,
}

impl LogStore for SlowStore {
    fn open(&self, _: &ThreadId) -> Result<Box<dyn ThreadLog>, LogError> {
        Ok(Box::new(SlowLog {
            clock: self.0.clone(),
            log: MemoryLog::default(),
            chunks: 0,
        }))
    }
}

impl ThreadLog for SlowLog {
    fn last_seq(&self) -> Option<Seq> {
        self.log.last_seq()
    }

    fn append(&mut self, entry: &ThreadLogEntry) -> Result<(), LogError> {
        self.append_batch(std::slice::from_ref(entry))
    }

    fn append_batch(&mut self, entries: &[ThreadLogEntry]) -> Result<(), LogError> {
        if entries
            .iter()
            .any(|entry| matches!(entry.event, ThreadEvent::MessageChunk { .. }))
        {
            self.clock
                .block_on(async { tokio::time::sleep(Duration::from_millis(1)).await });
        }
        for entry in entries {
            match &entry.event {
                ThreadEvent::MessageChunk { text } => {
                    assert_eq!(text.parse::<usize>().unwrap(), self.chunks);
                    self.chunks += 1;
                }
                ThreadEvent::TurnEnd { reason, .. } => {
                    assert_eq!(*reason, StopReason::Completed);
                    assert_eq!(self.chunks, CHUNKS);
                }
                _ => {}
            }
        }
        self.log.append_batch(entries)
    }

    fn read_after(&self, after: Option<Seq>) -> Result<Vec<ThreadLogEntry>, LogError> {
        self.log.read_after(after)
    }
}

#[expect(
    clippy::print_stdout,
    reason = "reports the measured peak when run with --nocapture"
)]
#[tokio::test(start_paused = true)]
async fn a_slow_recorder_saves_two_hundred_thousand_chunks_in_order_with_bounded_output() {
    let (send, peak) = oneshot::channel();
    let (commands, mut events) = spawn_with_store(
        Box::new(Burst { peak: Some(send) }),
        Vec::new(),
        tokio::sync::watch::Sender::new(()),
        Arc::new(SlowStore(Handle::current())),
    )
    .await;
    commands
        .send(
            ThreadAction::Prompt {
                text: "go".into(),
                recorded: None,
            }
            .into(),
        )
        .unwrap();
    let give_up = std::time::Instant::now() + Duration::from_secs(30);
    'recording: loop {
        while let Some(event) = events.try_recv() {
            if matches!(event, EngineEvent::Thread { entry, .. }
                if matches!(entry.event, ThreadEvent::TurnEnd { reason: StopReason::Completed, .. }))
            {
                break 'recording;
            }
        }
        assert!(
            std::time::Instant::now() < give_up,
            "the recorder did not finish"
        );
        tokio::time::advance(Duration::from_millis(1)).await;
    }
    let (events, bytes) = peak.await.unwrap();
    println!("Peak outstanding: {events} events, {bytes} encoded bytes");
    assert!((2048..=2049).contains(&events));
    assert!(bytes < 4 * 1024 * 1024);
}
