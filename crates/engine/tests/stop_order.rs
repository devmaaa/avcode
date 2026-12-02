//! Stress the ordering of Stop and decisions arriving in the same instant.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::print_stdout)]

use std::time::Duration;

use avcode_engine::{EngineConfig, EngineEvents, Script, start};
use avcode_events::{
    Command, DriverSpec, EngineEvent, PermissionMode, PermissionOption, PermissionOptionId,
    PermissionOptionKind, Question, QuestionRequest, RequestId, ThreadEvent, ThreadId,
    ThreadLogEntry, ToolCall, ToolCallId, ToolKind,
};

const DELAYS_US: [u64; 5] = [0, 50, 200, 500, 1000];
const PATIENCE: Duration = Duration::from_secs(20);

async fn next(events: &mut EngineEvents) -> EngineEvent {
    tokio::time::timeout(PATIENCE, events.recv())
        .await
        .expect("an engine event in time")
        .expect("the engine is running")
}

async fn until_turn_end(events: &mut EngineEvents, thread: &ThreadId) -> Vec<ThreadLogEntry> {
    let mut entries = Vec::new();
    loop {
        if let EngineEvent::Thread { thread: of, entry } = next(events).await
            && &of == thread
        {
            let done = matches!(entry.event, ThreadEvent::TurnEnd { .. });
            entries.push(entry);
            if done {
                return entries;
            }
        }
    }
}

fn label(event: &ThreadEvent) -> &'static str {
    match event {
        ThreadEvent::TurnStopRequested => "Stop",
        ThreadEvent::PermissionRequest { .. } => "PermReq",
        ThreadEvent::PermissionResolved { .. } => "PermResolved",
        ThreadEvent::QuestionRequested { .. } => "QReq",
        ThreadEvent::QuestionResolved { .. } => "QResolved",
        ThreadEvent::TurnEnd { .. } => "End",
        ThreadEvent::ToolCall(..) => "Tool",
        ThreadEvent::ToolCallUpdate(..) => "ToolUpd",
        ThreadEvent::UserMessage { .. } => "User",
        _ => "other",
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "run under load with AVCODE_STOP_TEST_PAIRS set to the number of permission and question pairs"]
async fn decisions_never_cancel_before_stop_is_recorded() {
    let iterations: usize = std::env::var("AVCODE_STOP_TEST_PAIRS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(200);
    let (engine, mut events) = start(race_scripts()).unwrap();
    let mut wrong = Vec::new();
    let mut counts = std::collections::BTreeMap::<String, usize>::new();
    let mut request = 1;
    for i in 0..iterations {
        for kind in ["perm", "question"] {
            let micros = DELAYS_US[i % DELAYS_US.len()];
            let script = format!("{kind}-{micros}");
            request += 1;
            let _ = engine.send(Command::StartThread {
                choice: Default::default(),
                initial_prompt: None,
                request: RequestId(request),
                driver: DriverSpec::Scripted {
                    script: script.clone(),
                },
                parent: None,
                working_directory: None,
                permission_mode: PermissionMode::default(),
            });
            let thread = loop {
                if let EngineEvent::ThreadStarted { thread, .. } = next(&mut events).await {
                    break thread.id;
                }
            };
            let _ = engine.send(Command::SendPrompt {
                request: None,
                thread: thread.clone(),
                text: "go".into(),
            });
            // Jitter the stop around the moment the decision arrives.
            let spin = std::time::Instant::now();
            let wait = Duration::from_micros((i as u64 * 37) % 1500);
            while spin.elapsed() < wait {
                std::hint::spin_loop();
            }
            let _ = engine.send(Command::CancelTurn {
                request: None,
                thread: thread.clone(),
            });
            let entries = until_turn_end(&mut events, &thread).await;
            let labels: Vec<_> = entries.iter().map(|e| label(&e.event)).collect();
            let shape = labels.join(",");
            *counts.entry(format!("{kind}: {shape}")).or_default() += 1;
            let stop = labels.iter().position(|l| *l == "Stop");
            let resolved = labels
                .iter()
                .position(|l| *l == "PermResolved" || *l == "QResolved");
            if let Some(resolved) = resolved
                && stop.is_none_or(|stop| stop > resolved)
            {
                wrong.push(format!("{script} #{i}: {shape}"));
            }
            let _ = engine.send(Command::DeleteThread {
                request: None,
                thread: thread.clone(),
            });
        }
    }
    for (shape, count) in &counts {
        println!("{count:5}  {shape}");
    }
    println!("wrong order: {}", wrong.len());
    for line in wrong.iter().take(10) {
        println!("  {line}");
    }
    assert!(wrong.is_empty());
}

fn race_scripts() -> EngineConfig {
    let tool = ToolCallId::new("t1");
    let options = vec![
        PermissionOption {
            id: PermissionOptionId::new("allow"),
            label: "Allow".into(),
            kind: PermissionOptionKind::AllowOnce,
        },
        PermissionOption {
            id: PermissionOptionId::new("reject"),
            label: "Reject".into(),
            kind: PermissionOptionKind::RejectOnce,
        },
    ];
    let question = QuestionRequest {
        tool_call: None,
        subagent: None,
        title: None,
        questions: vec![Question {
            key: "q".into(),
            text: "Which?".into(),
            free_text: true,
            required: true,
            ..Question::default()
        }],
    };
    let mut config = EngineConfig::default();
    for micros in DELAYS_US {
        let delay = Duration::from_micros(micros);
        config = config
            .script(
                format!("perm-{micros}"),
                Script::new()
                    .emit(
                        Duration::ZERO,
                        ThreadEvent::ToolCall(ToolCall::new(tool.clone(), "Edit", ToolKind::Edit)),
                    )
                    .ask_permission(delay, tool.clone(), options.clone()),
            )
            .script(
                format!("question-{micros}"),
                Script::new().ask_question(delay, question.clone()),
            );
    }
    config
}
