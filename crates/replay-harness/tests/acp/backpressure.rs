use super::*;

#[tokio::test]
async fn a_blocking_replay_can_write_before_reading_the_rest_of_a_large_prompt() {
    let prompt_text = backpressure_support::large_prompt();
    let noise = update(&json!({"sessionUpdate":"replay_ping","pad":"x".repeat(4096)}));
    let mut replay = Replay::start(|directory| {
        let mut steps = turn(directory, &[]);
        steps.pop();
        steps.extend([
            json!({"read_input_prefix":4096}),
            backpressure_support::repeat(&noise, 256),
            prompt(4, &prompt_text),
            completed(4),
        ]);
        steps
    })
    .await;
    replay.prompt(&prompt_text);
    assert_eq!(end(&replay.until_end().await, StopReason::Completed), None);
}

#[tokio::test]
async fn a_partial_prompt_is_uncertain_and_retires_the_connection() {
    let mut replay = Replay::start(|directory| {
        let mut steps = turn(directory, &[]);
        steps.pop();
        steps.extend(backpressure_support::close_during_write());
        steps
    })
    .await;
    replay.prompt(&backpressure_support::large_prompt());
    let events = replay.until_end().await;
    assert!(
        end(&events, StopReason::Failed)
            .unwrap()
            .contains("may have received part")
    );
    backpressure_support::assert_retired(replay.directory.path()).await;
}

use avcode_engine::{LogError, LogStore, MemoryLog, ThreadLog};
use avcode_events::{PermissionOptionKind, PermissionOutcome, QuestionAnswer, ThreadLogEntry};
use std::sync::{Arc, Condvar, Mutex};

#[derive(Debug, Default)]
struct Pause {
    state: Mutex<(usize, usize)>,
    changed: Condvar,
}

impl Pause {
    fn arrived(&self, batch: usize) -> bool {
        self.state.lock().unwrap().0 >= batch
    }

    fn release(&self, count: usize) {
        self.state.lock().unwrap().1 = count;
        self.changed.notify_all();
    }

    fn pause_batch(&self) {
        let mut state = self.state.lock().unwrap();
        state.0 += 1;
        drop(
            self.changed
                .wait_while(state, |(batch, allowed)| batch > allowed)
                .unwrap(),
        );
    }
}

struct Release(Arc<Pause>);

impl Drop for Release {
    fn drop(&mut self) {
        self.0.release(usize::MAX);
    }
}

#[derive(Debug)]
struct PausingStore(Arc<Pause>);

impl LogStore for PausingStore {
    fn open(&self, _: &ThreadId) -> Result<Box<dyn ThreadLog>, LogError> {
        Ok(Box::new(PausingLog(self.0.clone(), MemoryLog::default())))
    }
}

#[derive(Debug)]
struct PausingLog(Arc<Pause>, MemoryLog);

impl ThreadLog for PausingLog {
    fn last_seq(&self) -> Option<Seq> {
        self.1.last_seq()
    }

    fn append(&mut self, entry: &ThreadLogEntry) -> Result<(), LogError> {
        self.append_batch(std::slice::from_ref(entry))
    }

    fn append_batch(&mut self, entries: &[ThreadLogEntry]) -> Result<(), LogError> {
        if entries
            .iter()
            .any(|entry| matches!(entry.event, ThreadEvent::MessageChunk { .. }))
        {
            self.0.pause_batch();
        }
        self.1.append_batch(entries)
    }

    fn read_after(&self, after: Option<Seq>) -> Result<Vec<ThreadLogEntry>, LogError> {
        self.1.read_after(after)
    }
}

fn held_plan(project: &Path) -> Vec<Value> {
    let permission = json!({
        "expect":{"id":"permission-1","jsonrpc":"2.0","result":{"outcome":{"outcome":"selected","optionId":"no"}}}
    });
    let question = json!({
        "expect":{"id":"form","jsonrpc":"2.0","result":{"action":"decline"}}
    });
    let stop = json!({"expect":{"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":SESSION}}});
    turn(
        project,
        &[
            recording("permission-allow"),
            recording("elicitation-form"),
            backpressure_support::repeat(&message(&"x".repeat(220)), 2048),
            json!({"write":{"path":"filled","text":""}}),
            permission,
            question,
            json!({"write":{"path":"answers","text":""}}),
            stop,
            json!({"write":{"path":"stopped","text":""}}),
            recording("cancelled-error"),
        ],
    )
}

async fn until(mut ready: impl FnMut() -> bool) {
    tokio::time::timeout(PATIENCE, async {
        while !ready() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
}

async fn queue_saved_answers(replay: &mut Replay, permission: Command, question: Command) {
    replay.engine.send(permission).unwrap();
    replay.engine.send(question).unwrap();
    let fence = RequestId(42);
    replay
        .engine
        .send(Command::ListHarnessCatalogues { request: fence })
        .unwrap();
    loop {
        if let EngineEvent::HarnessCatalogues { request, .. } = next(&mut replay.events).await
            && request == fence
        {
            return;
        }
    }
}

async fn answer_requests(replay: &mut Replay) -> (Command, Command) {
    let mut permission = None;
    let mut question = None;
    while permission.is_none() || question.is_none() {
        match replay.event().await {
            ThreadEvent::PermissionRequest { id, options, .. } => {
                let option = options
                    .into_iter()
                    .find(|option| option.kind == PermissionOptionKind::RejectOnce)
                    .unwrap()
                    .id;
                permission = Some(Command::AnswerPermission {
                    reviewed_through: None,
                    thread: replay.thread.clone(),
                    id,
                    outcome: PermissionOutcome::Selected { option },
                    request: None,
                });
            }
            ThreadEvent::QuestionRequested { id, .. } => {
                question = Some(Command::AnswerQuestion {
                    thread: replay.thread.clone(),
                    id,
                    answer: QuestionAnswer::Declined,
                    request: None,
                });
            }
            _ => {}
        }
    }
    (permission.unwrap(), question.unwrap())
}

#[tokio::test]
async fn a_held_acp_exchange_writes_both_answers_and_stop() {
    let pause = Arc::new(Pause::default());
    let mut replay = Replay::start_with(held_plan, PermissionMode::Ask, |path| {
        config(path).log_store(Arc::new(PausingStore(pause.clone())))
    })
    .await;
    let _release = Release(pause.clone());
    replay.prompt(PROMPT);
    let (permission, question) = answer_requests(&mut replay).await;
    let path = replay.directory.path().to_owned();
    until(|| pause.arrived(1) && path.join("filled").is_file()).await;
    tokio::time::sleep(Duration::from_millis(3100)).await;
    queue_saved_answers(&mut replay, permission, question).await;
    pause.release(1);
    until(|| pause.arrived(2) && path.join("answers").is_file()).await;
    replay.cancel();
    until(|| path.join("stopped").is_file()).await;
    pause.release(usize::MAX);

    let mut notices = 0;
    loop {
        if let EngineEvent::Thread { entry, .. } = next(&mut replay.events).await {
            match entry.event {
                ThreadEvent::TurnProgress { stalled: true } => {
                    panic!("reported a stall while saving")
                }
                ThreadEvent::EngineNotice { text } if text == "avcode is still saving output." => {
                    notices += 1;
                }
                ThreadEvent::TurnEnd { reason, detail, .. } => {
                    assert_eq!(reason, StopReason::Cancelled);
                    assert_eq!(detail, None);
                    assert_eq!(notices, 1);
                    return;
                }
                _ => {}
            }
        }
    }
}

#[tokio::test]
async fn a_stop_that_fills_the_hard_cap_retires_the_group_and_marks_the_prefix() {
    let pause = Arc::new(Pause::default());
    let mut replay = Replay::start_with(
        |path| {
            let chunk = message("Output. ");
            turn(
                path,
                &[
                    json!({"lock":"stopping.lock"}),
                    backpressure_support::repeat(&chunk, 2048),
                    json!({"write":{"path":"filled","text":""}}),
                    json!({"expect":{"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":SESSION}}}),
                    backpressure_support::repeat(&chunk, 9000),
                    json!({"wait_file":"release-stopping"}),
                ],
            )
        },
        PermissionMode::Ask,
        |path| config(path).log_store(Arc::new(PausingStore(pause.clone()))),
    ).await;
    let _release = Release(pause.clone());
    replay.prompt(PROMPT);
    let path = replay.directory.path();
    until(|| pause.arrived(1) && path.join("filled").is_file()).await;
    replay.cancel();
    let lock = std::fs::File::options()
        .write(true)
        .open(path.join("stopping.lock"))
        .unwrap();
    until(|| lock.try_lock().is_ok()).await;
    pause.release(usize::MAX);
    loop {
        if let EngineEvent::Thread { entry, .. } = next(&mut replay.events).await
            && let ThreadEvent::TurnEnd { reason, detail, .. } = entry.event
        {
            assert_eq!(reason, StopReason::Cancelled);
            assert!(
                detail
                    .unwrap()
                    .contains("remaining output reached the limit")
            );
            return;
        }
    }
}

const BIG: usize = 900 * 1024;

fn big_message(fill: char) -> Value {
    message(&fill.to_string().repeat(BIG))
}

#[tokio::test]
async fn large_acp_frames_hold_at_the_byte_mark_and_complete_in_order() {
    let pause = Arc::new(Pause::default());
    let mut replay = Replay::start_with(
        |path| {
            turn(
                path,
                &[
                    backpressure_support::repeat(&big_message('y'), 40),
                    json!({"write":{"path":"filled","text":""}}),
                    completed(4),
                ],
            )
        },
        PermissionMode::Ask,
        |path| config(path).log_store(Arc::new(PausingStore(pause.clone()))),
    )
    .await;
    let _release = Release(pause.clone());
    replay.prompt(PROMPT);
    until(|| pause.arrived(1)).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(
        !replay.directory.path().join("filled").exists(),
        "the harness should be slowed through its pipe while the recorder is paused"
    );
    pause.release(usize::MAX);
    let events = replay.until_end().await;
    assert_eq!(end(&events, StopReason::Completed), None);
    let text = text(&events);
    assert_eq!(text.len(), 40 * BIG);
    assert!(text.bytes().all(|byte| byte == b'y'));
    assert!(!events.iter().any(
        |event| matches!(event, ThreadEvent::EngineNotice { text } if text.contains("incomplete"))
    ));
}

#[tokio::test]
async fn a_stop_reaches_the_byte_hard_cap_with_large_acp_frames() {
    let pause = Arc::new(Pause::default());
    let mut replay = Replay::start_with(
        |path| {
            turn(
                path,
                &[
                    json!({"lock":"stopping.lock"}),
                    backpressure_support::repeat(&big_message('z'), 6),
                    json!({"write":{"path":"filled","text":""}}),
                    json!({"expect":{"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":SESSION}}}),
                    backpressure_support::repeat(&big_message('z'), 30),
                    json!({"wait_file":"release-stopping"}),
                ],
            )
        },
        PermissionMode::Ask,
        |path| config(path).log_store(Arc::new(PausingStore(pause.clone()))),
    )
    .await;
    let _release = Release(pause.clone());
    replay.prompt(PROMPT);
    let path = replay.directory.path().to_owned();
    until(|| pause.arrived(1) && path.join("filled").is_file()).await;
    replay.cancel();
    let lock = std::fs::File::options()
        .write(true)
        .open(path.join("stopping.lock"))
        .unwrap();
    until(|| lock.try_lock().is_ok()).await;
    pause.release(usize::MAX);
    loop {
        if let EngineEvent::Thread { entry, .. } = next(&mut replay.events).await
            && let ThreadEvent::TurnEnd { reason, detail, .. } = entry.event
        {
            assert_eq!(reason, StopReason::Cancelled);
            let detail = detail.unwrap();
            assert!(
                detail.contains("remaining output reached the limit"),
                "{detail}"
            );
            return;
        }
    }
}
