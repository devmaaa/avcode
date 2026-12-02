use super::*;

#[tokio::test]
async fn a_blocking_replay_can_write_before_reading_the_rest_of_a_large_prompt() {
    let prompt = backpressure_support::large_prompt();
    let noise = frame(&json!({"method":"replay/ping","params":{"pad":"x".repeat(4096)}}));
    let mut replay = Replay::start(&[
        json!({"read_input_prefix":4096}),
        backpressure_support::repeat(&noise, 256),
        turn(3, &prompt),
        turn_reply(3, "turn-1"),
        turn_end("turn-1", "completed"),
    ])
    .await;
    replay.prompt(&prompt);
    end(&replay.until_end().await, StopReason::Completed);
}

#[tokio::test]
async fn a_partial_prompt_is_uncertain_and_retires_the_connection() {
    let mut replay = Replay::start(&backpressure_support::close_during_write()).await;
    replay.prompt(&backpressure_support::large_prompt());
    let events = replay.until_end().await;
    assert!(
        end(&events, StopReason::Failed)
            .unwrap()
            .contains("may have received part")
    );
    backpressure_support::assert_retired(replay.directory.path()).await;
}

#[tokio::test]
async fn one_codex_frame_over_the_event_cap_saves_its_prefix_and_keeps_reading() {
    let oversized = frame(&json!({"method":"item/completed","params":{
        "threadId":SESSION,"turnId":"turn-1","item":{"id":"thought","type":"reasoning",
            "summary":vec!["thought"; 9_000],"content":[]}
    }}));
    let after = frame(&json!({"method":"item/agentMessage/delta","params":{
        "threadId":SESSION,"turnId":"turn-1","itemId":"answer","delta":"after over-cap frame"
    }}));
    let mut replay = Replay::start(&[
        turn(3, PROMPT),
        turn_reply(3, "turn-1"),
        oversized,
        after,
        turn_end("turn-1", "completed"),
    ])
    .await;
    replay.prompt(PROMPT);
    backpressure_support::assert_incomplete_then_completed(&mut replay.events).await;
}

#[tokio::test]
async fn streamed_tool_output_has_a_bounded_log() {
    let bytes = 2 * 1024 * 1024;
    let measurement = long_command_output(bytes, StopReason::Completed).await;
    assert!(
        measurement.stored <= 1_100_000,
        "{} encoded bytes",
        measurement.stored
    );
    assert_eq!(measurement.terminals, [16_384, 16_384]);
    assert_eq!(measurement.omitted, bytes - 32_768);
}

#[tokio::test]
async fn forced_stop_and_harness_exit_keep_the_latest_capped_output() {
    let bytes = 2 * 1024 * 1024;
    for reason in [StopReason::Cancelled, StopReason::Failed] {
        let measurement = long_command_output(bytes, reason).await;
        assert_eq!(measurement.terminals, [16_384, 16_384], "{reason:?}");
        assert_eq!(measurement.omitted, bytes - 32_768, "{reason:?}");
    }
}

#[tokio::test]
#[ignore = "measures a 64 MiB command replay"]
#[expect(clippy::print_stdout, reason = "prints the tool storage benchmark")]
async fn measure_sixty_four_mib_of_command_output() {
    let measurement = long_command_output(64 * 1024 * 1024, StopReason::Completed).await;
    println!(
        "64 MiB command output: {} encoded log bytes, {} SQLite bytes, Completed",
        measurement.stored, measurement.database,
    );
}

#[derive(Default)]
struct Measurement {
    stored: usize,
    database: u64,
    terminals: Vec<usize>,
    omitted: usize,
}

impl Measurement {
    fn record(&mut self, event: &ThreadEvent) {
        use avcode_events::ToolCallContent;

        self.stored += serde_json::to_vec(event).unwrap().len();
        let ThreadEvent::ToolCallUpdate(update) = event else {
            return;
        };
        if !update.status.is_some_and(ToolStatus::is_finished) {
            return;
        }
        for item in update.content.iter().flatten() {
            match item {
                ToolCallContent::Terminal { output, .. } => self.terminals.push(output.len()),
                ToolCallContent::TerminalOmitted { omitted_bytes } => {
                    self.omitted += *omitted_bytes as usize;
                }
                _ => {}
            }
        }
    }
}

async fn long_command_output(bytes: usize, ending: StopReason) -> Measurement {
    use avcode_events::ReplayPage;
    use avcode_storage::Store;

    let chunk = frame(
        &json!({"method":"item/commandExecution/outputDelta","params":{
            "threadId":SESSION,"turnId":"turn-1","itemId":"command","delta":"x".repeat(4095) + "\n"
        }}),
    );
    let item = |method: &str, status: &str| {
        frame(&json!({"method":method,"params":{
            "threadId":SESSION,"turnId":"turn-1","item":{
                "id":"command","type":"commandExecution","command":"generated output","status":status
            }
        }}))
    };
    let mut steps = vec![
        turn(3, PROMPT),
        turn_reply(3, "turn-1"),
        item("item/started", "inProgress"),
        backpressure_support::repeat(&chunk, bytes / 4096),
    ];
    match ending {
        StopReason::Completed => steps.extend([
            item("item/completed", "completed"),
            turn_end("turn-1", "completed"),
        ]),
        StopReason::Cancelled => steps.extend([
            frame(&json!({"method":"item/agentMessage/delta","params":{
                "threadId":SESSION,"turnId":"turn-1","itemId":"marker","delta":"output generated"
            }})),
            json!("hang"),
        ]),
        _ => steps.push(json!({"exit":1})),
    }
    let mut replay = Replay::start(&steps).await;
    replay.prompt(PROMPT);
    tokio::time::timeout(Duration::from_secs(240), async {
        loop {
            if let EngineEvent::Thread { entry, .. } = replay.events.recv().await.unwrap() {
                if let ThreadEvent::TurnEnd { reason, detail, .. } = entry.event {
                    assert_eq!(reason, ending, "{detail:?}");
                    break;
                }
                if matches!(&entry.event, ThreadEvent::MessageChunk { text } if text == "output generated") {
                    let _ = replay.engine.send(Command::CancelTurn {
                        request: None,
                        thread: replay.thread.clone(),
                    });
                }
            }
        }
    })
    .await
    .unwrap();
    replay.engine.shutdown();
    let path = replay.directory.path().join("threads.sqlite");
    let database = path.metadata().unwrap().len();
    let store = Store::open(path).unwrap();
    let range = ReplayPage {
        before: None,
        limit: 512,
        forward: true,
    };
    let mut after = None;
    let mut measurement = Measurement {
        database,
        ..Measurement::default()
    };
    loop {
        let page = store.read_page(&replay.thread, after, range).unwrap();
        let Some(last) = page.entries.last() else {
            break;
        };
        for entry in &page.entries {
            measurement.record(&entry.event);
        }
        after = Some(last.seq);
    }
    measurement
}
