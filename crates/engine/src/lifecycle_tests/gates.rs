use std::future::Future;
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, Sender, channel};

use avcode_events::{
    PermissionOption, PermissionOptionId, PermissionOptionKind, ToolCall, ToolCallId, ToolKind,
};
use tokio::sync::oneshot;

use super::*;

pub(super) async fn within<T>(future: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(5), future)
        .await
        .expect("the gate was reached")
}

#[derive(Debug)]
struct SaveGate {
    matches: fn(&ThreadEvent) -> bool,
    reached: oneshot::Sender<()>,
    release: Receiver<()>,
}

#[derive(Debug)]
struct GatedLog {
    log: MemoryLog,
    gate: Arc<Mutex<Option<SaveGate>>>,
}

#[derive(Debug)]
pub(super) struct SharedGate(Arc<Mutex<Option<SaveGate>>>);

pub(super) struct Blocked {
    reached: oneshot::Receiver<()>,
    release: Sender<()>,
}

pub(super) fn gate(matches: fn(&ThreadEvent) -> bool) -> (Blocked, SharedGate) {
    let (at, reached) = oneshot::channel();
    let (release, signal) = channel();
    let gate = SaveGate {
        matches,
        reached: at,
        release: signal,
    };
    (
        Blocked { reached, release },
        SharedGate(Arc::new(Mutex::new(Some(gate)))),
    )
}

impl Blocked {
    pub(super) async fn entered(self) -> Sender<()> {
        within(self.reached).await.unwrap();
        self.release
    }
}

impl LogStore for SharedGate {
    fn open(&self, _: &ThreadId) -> Result<Box<dyn ThreadLog>, LogError> {
        Ok(Box::new(GatedLog {
            log: MemoryLog::default(),
            gate: self.0.clone(),
        }))
    }
}

impl ThreadLog for GatedLog {
    fn append(&mut self, entry: &ThreadLogEntry) -> Result<(), LogError> {
        self.append_batch(std::slice::from_ref(entry))
    }

    fn append_batch(&mut self, entries: &[ThreadLogEntry]) -> Result<(), LogError> {
        let gate = {
            let mut slot = self.gate.lock().unwrap();
            if slot
                .as_ref()
                .is_some_and(|gate| entries.iter().any(|entry| (gate.matches)(&entry.event)))
            {
                slot.take()
            } else {
                None
            }
        };
        if let Some(gate) = gate {
            let _ = gate.reached.send(());
            let _ = gate.release.recv();
        }
        self.log.append_batch(entries)
    }

    fn last_seq(&self) -> Option<Seq> {
        self.log.last_seq()
    }

    fn read_after(&self, after: Option<Seq>) -> Result<Vec<ThreadLogEntry>, LogError> {
        self.log.read_after(after)
    }
}

pub(super) struct TestDriver {
    id: usize,
    ready: Option<mpsc::UnboundedSender<String>>,
    cancelled: Option<mpsc::UnboundedSender<String>>,
    stop_release: Option<tokio::sync::watch::Receiver<bool>>,
    retired: Option<mpsc::UnboundedSender<usize>>,
}

impl TestDriver {
    pub(super) fn new(id: usize) -> Self {
        Self {
            id,
            ready: None,
            cancelled: None,
            stop_release: None,
            retired: None,
        }
    }

    pub(super) fn stop_after(mut self, release: tokio::sync::watch::Receiver<bool>) -> Self {
        self.stop_release = Some(release);
        self
    }

    pub(super) fn on_drop(mut self, retired: mpsc::UnboundedSender<usize>) -> Self {
        self.retired = Some(retired);
        self
    }
    pub(super) fn observed(
        mut self,
        ready: mpsc::UnboundedSender<String>,
        cancelled: mpsc::UnboundedSender<String>,
    ) -> Self {
        self.ready = Some(ready);
        self.cancelled = Some(cancelled);
        self
    }
}

impl Drop for TestDriver {
    fn drop(&mut self) {
        if let Some(retired) = &self.retired {
            let _ = retired.send(self.id);
        }
    }
}

impl DriverSession for TestDriver {
    fn supported_permission_mode(&self, requested: PermissionMode) -> Option<PermissionMode> {
        Some(requested)
    }

    fn run_turn(
        &mut self,
        prompt: Prompt,
        turn: Turn,
    ) -> BoxFuture<'_, Result<StopReason, DriverError>> {
        Box::pin(async move {
            let text = prompt.text;
            if let Some(ready) = &self.ready {
                let _ = ready.send(text.clone());
            }
            if text == "wait" {
                turn.cancelled().await;
                if let Some(cancelled) = &self.cancelled {
                    let _ = cancelled.send(text);
                }
                if let Some(release) = &mut self.stop_release {
                    let _ = release.wait_for(|released| *released).await;
                }
                return Ok(StopReason::Cancelled);
            }
            if matches!(
                text.as_str(),
                "ask" | "drop permission reply" | "unknown failure" | "late tool title"
            ) {
                let answer = turn.request_permission_with_details(
                    ToolCallId::new("tool"),
                    vec![PermissionOption {
                        id: PermissionOptionId::new("allow"),
                        label: "Allow".into(),
                        kind: PermissionOptionKind::AllowOnce,
                    }],
                    None,
                    PermissionDetails::default().prepared(),
                );
                if text == "unknown failure" {
                    turn.emit(ThreadEvent::Unknown);
                    return Err(DriverError::new("harness failed"));
                }
                if text == "late tool title" {
                    turn.emit(ThreadEvent::ToolCall(ToolCall::new(
                        ToolCallId::new("tool"),
                        "Read notes",
                        ToolKind::Read,
                    )));
                }
                if text == "drop permission reply" {
                    turn.cancelled().await;
                    drop(answer);
                    return Ok(StopReason::Cancelled);
                }
                answer.await;
                return Ok(StopReason::Completed);
            }
            if text == "burst" {
                for i in 0..event_delivery::CAPACITY * 3 {
                    turn.emit(ThreadEvent::MessageChunk {
                        text: format!("chunk {i}"),
                    });
                }
            }
            if matches!(text.as_str(), "start background" | "end background") {
                let status = if text == "start background" {
                    avcode_events::SubagentStatus::Running
                } else {
                    avcode_events::SubagentStatus::Completed
                };
                turn.emit(ThreadEvent::Subagent {
                    id: "background".into(),
                    parent: None,
                    status,
                    title: None,
                    tool_call: None,
                });
            }
            let chunk = if text == "lock" {
                text.clone()
            } else {
                format!("{}:{text}", self.id)
            };
            turn.emit(ThreadEvent::MessageChunk { text: chunk });
            if text == "ignore" {
                std::future::pending().await
            } else {
                Ok(StopReason::Completed)
            }
        })
    }
}
