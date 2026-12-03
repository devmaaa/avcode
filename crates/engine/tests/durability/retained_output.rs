use avcode_events::{ToolCall, ToolCallContent, ToolCallUpdate, ToolKind};

use super::*;

#[tokio::test]
async fn a_large_reply_keeps_its_live_sequences_in_pages_and_after_restart() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.sqlite");
    let text = "\n🦀\u{1}\\\"".repeat(50_000);
    let script = Script::new().emit(
        Duration::ZERO,
        ThreadEvent::MessageChunk { text: text.clone() },
    );
    let (engine, mut events) = start(config(&path).script("large", script)).unwrap();
    let (id, _) = create(&engine, &mut events, 1, "large", None).await;
    prompt(&engine, &id, "Send a large reply.");
    let live = turn(&mut events, &id).await;
    let after = live.first().unwrap().seq;
    assert_eq!(reply(&live), text);
    assert_eq!(
        pages(&engine, &mut events, &id, Some(after)).await,
        live[1..]
    );
    drop(engine);

    let (engine, mut events) = start(config(&path)).unwrap();
    let reopened = pages(&engine, &mut events, &id, None).await;
    assert_eq!(reply(&reopened), text);
    assert_eq!(&reopened[1..], live);
}

fn reply(entries: &[ThreadLogEntry]) -> String {
    entries
        .iter()
        .filter_map(|entry| match &entry.event {
            ThreadEvent::MessageChunk { text } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn a_large_raw_only_patch_keeps_content_absent_live_and_on_replay() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.sqlite");
    let id = ToolCallId::new("read");
    let mut call = ToolCall::new(id.clone(), "Read file", ToolKind::Read);
    call.content.push(ToolCallContent::Text {
        text: "Keep this result".into(),
    });
    let mut patch = ToolCallUpdate::new(id);
    patch.raw_input = Some("🦀".repeat(20_000));
    let script = Script::new()
        .emit(Duration::ZERO, ThreadEvent::ToolCall(call))
        .emit(Duration::ZERO, ThreadEvent::ToolCallUpdate(patch));
    let (engine, mut events) = start(config(&path).script("large", script)).unwrap();
    let (thread, _) = create(&engine, &mut events, 1, "large", None).await;
    prompt(&engine, &thread, "Read this file.");
    let live = turn(&mut events, &thread).await;
    assert!(live.iter().any(|entry| matches!(
        &entry.event, ThreadEvent::ToolCallUpdate(patch)
            if patch.content.is_none() && patch.payload.raw_input_bytes == Some(80_002)
    )));
    drop(engine);

    let (engine, mut events) = start(config(&path)).unwrap();
    let reopened = pages(&engine, &mut events, &thread, None).await;
    assert_eq!(&reopened[1..], live);
}

#[tokio::test]
async fn native_text_and_an_interrupted_question_replay_as_live() {
    use avcode_events::{NativeSubagentItem, Question, QuestionRequest};

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.sqlite");
    let text = "🦀\t\n".repeat(52_000);
    let script = Script::new()
        .stream_message(Duration::ZERO, "The last complete reply.", &[1, 3])
        .emit(
            Duration::ZERO,
            ThreadEvent::NativeSubagentEntry {
                id: "child".into(),
                item: NativeSubagentItem::MessageChunk { text: text.clone() },
                owning_turn_start: None,
            },
        )
        .ask_question(
            Duration::ZERO,
            QuestionRequest {
                title: Some("Continue?".into()),
                questions: vec![Question {
                    key: "continue".into(),
                    text: "How should I continue?".into(),
                    free_text: true,
                    required: true,
                    ..Default::default()
                }],
                ..Default::default()
            },
        );
    let config = || config(&path).script("question", script.clone());
    let (engine, mut events) = start(config()).unwrap();
    let (id, initial) = create(&engine, &mut events, 1, "question", None).await;
    prompt(&engine, &id, "Review the change.");
    let mut observed = vec![initial];
    loop {
        let entry = live(&mut events, &id).await;
        let reached = matches!(entry.event, ThreadEvent::QuestionRequested { .. });
        observed.push(entry);
        if reached {
            break;
        }
    }
    drop(engine);

    let (engine, mut events) = start(config()).unwrap();
    let repaired = pages(&engine, &mut events, &id, None).await;
    assert_eq!(&repaired[..observed.len()], observed);
    assert_eq!(reply(&repaired), "The last complete reply.");
    let recovered: String = repaired
        .iter()
        .filter_map(|entry| match &entry.event {
            ThreadEvent::NativeSubagentEntry {
                item: NativeSubagentItem::MessageChunk { text },
                owning_turn_start: Some(Seq(2)),
                ..
            } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(recovered, text);
    assert_eq!(
        repaired
            .iter()
            .filter(|entry| matches!(entry.event, ThreadEvent::TurnEnd { .. }))
            .count(),
        1
    );
    assert!(matches!(
        repaired.last().unwrap().event,
        ThreadEvent::TurnEnd {
            reason: StopReason::Interrupted,
            ..
        }
    ));
    assert!(matches!(
        repaired[repaired.len() - 2].event,
        ThreadEvent::QuestionResolved { .. }
    ));
}

#[tokio::test]
async fn a_proposed_plan_survives_across_pages_until_its_authoritative_end() {
    use avcode_events::{ToolPayload, ToolStatus};

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.sqlite");
    let id = ToolCallId::new("plan");
    let draft = "🦀\n".repeat(75_000);
    let final_plan = format!("{}\nVerify the last step.", "🦀".repeat(18_000));
    let script = Script::new()
        .emit(
            Duration::ZERO,
            ThreadEvent::ToolCall(ToolCall::new(id.clone(), "Proposed plan", ToolKind::Think)),
        )
        .emit(
            Duration::ZERO,
            ThreadEvent::ProposedPlanChunk {
                id: id.clone(),
                text: draft.clone(),
            },
        )
        .emit(
            Duration::ZERO,
            ThreadEvent::ToolCallUpdate(
                ToolCallUpdate::new(id)
                    .status(ToolStatus::Completed)
                    .content(vec![ToolCallContent::Text {
                        text: final_plan.clone(),
                    }]),
            ),
        );
    let (engine, mut events) = start(config(&path).script("plan", script)).unwrap();
    let (thread, _) = create(&engine, &mut events, 1, "plan", None).await;
    prompt(&engine, &thread, "Make a plan.");
    let live = turn(&mut events, &thread).await;
    drop(engine);

    let (engine, mut events) = start(config(&path)).unwrap();
    let reopened = pages(&engine, &mut events, &thread, None).await;
    assert_eq!(&reopened[1..], live);
    let draft_replayed: String = reopened
        .iter()
        .filter_map(|entry| match &entry.event {
            ThreadEvent::ProposedPlanChunk { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(draft_replayed, draft);
    let seq = reopened
        .iter()
        .find_map(|entry| match &entry.event {
            ThreadEvent::ToolCallUpdate(ToolCallUpdate {
                payload: ToolPayload { content_at, .. },
                ..
            }) => *content_at,
            _ => None,
        })
        .unwrap();
    engine
        .send(Command::ReadToolContent {
            thread: thread.clone(),
            seq,
            request: RequestId(90),
        })
        .unwrap();
    assert!(matches!(next(&mut events).await, EngineEvent::ToolContent {
        request: RequestId(90), content: Some(content), ..
    } if content == [ToolCallContent::Text { text: final_plan }]));
}

#[tokio::test]
async fn an_opening_records_its_folder_before_the_driver_replies() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.sqlite");
    let context = directory.path().join("work");
    std::fs::create_dir(&context).unwrap();
    let folder = context.to_string_lossy().into_owned();
    let (engine, mut events) = start(config(&path)).unwrap();
    engine
        .send(Command::StartThread {
            request: RequestId(20),
            driver: DriverSpec::Scripted {
                script: "reply".into(),
            },
            parent: None,
            working_directory: Some(folder.clone()),
            permission_mode: PermissionMode::Ask,
            initial_prompt: None,
            choice: Default::default(),
        })
        .unwrap();
    let EngineEvent::ThreadStarted { thread, .. } = next(&mut events).await else {
        panic!("expected a thread");
    };
    live(&mut events, &thread.id).await;
    prompt(&engine, &thread.id, "Inspect this folder.");
    let live = turn(&mut events, &thread.id).await;
    assert_eq!(
        live[1].event,
        ThreadEvent::TurnContext {
            working_directory: Some(folder),
            model: None
        }
    );
    assert!(live[1].time_ms >= live[0].time_ms);
    drop(engine);
    let (engine, mut events) = start(config(&path)).unwrap();
    assert_eq!(
        pages(&engine, &mut events, &thread.id, Some(Seq(1))).await,
        live
    );
}

#[tokio::test]
async fn first_and_follow_up_prompts_at_the_composer_limit_survive_paged_reopening() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.sqlite");
    let plain = "x".repeat(avcode_events::MAX_PROMPT_BYTES);
    let escaped = "\u{1}".repeat(avcode_events::MAX_PROMPT_BYTES - 1) + "y";
    for (request, first, second) in [(40, &plain, &escaped), (41, &escaped, &plain)] {
        let (engine, mut events) = start(config(&path)).unwrap();
        engine
            .send(Command::StartThread {
                choice: Default::default(),
                initial_prompt: Some(first.clone()),
                request: RequestId(request),
                driver: DriverSpec::Scripted {
                    script: "reply".into(),
                },
                parent: None,
                working_directory: None,
                permission_mode: PermissionMode::Ask,
            })
            .unwrap();
        let EngineEvent::ThreadStarted { thread, .. } = next(&mut events).await else {
            panic!("expected the thread");
        };
        let id = thread.id;
        let mut first_live = Vec::new();
        loop {
            match next(&mut events).await {
                EngineEvent::PromptAccepted {
                    thread,
                    request: accepted,
                    ..
                } => {
                    assert_eq!(thread, id);
                    assert_eq!(accepted, RequestId(request));
                }
                EngineEvent::Thread { thread, entry } => {
                    assert_eq!(thread, id);
                    let ended = matches!(entry.event, ThreadEvent::TurnEnd { .. });
                    first_live.push(entry);
                    if ended {
                        break;
                    }
                }
                other => panic!("unexpected event {other:?}"),
            }
        }
        prompt(&engine, &id, second);
        let second_live = turn(&mut events, &id).await;
        drop(engine);
        let (engine, mut events) = start(config(&path)).unwrap();
        let reopened = pages(&engine, &mut events, &id, None).await;
        let openings = |entries: Vec<ThreadLogEntry>| {
            entries
                .into_iter()
                .filter(|entry| entry.event.opens_turn())
                .collect::<Vec<_>>()
        };
        let expected = openings([first_live, second_live].concat());
        assert_eq!(expected.len(), 2);
        assert_eq!(openings(reopened), expected);
    }
}

#[tokio::test]
async fn a_waiting_permission_can_read_its_complete_omitted_input_and_diff() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.sqlite");
    let id = ToolCallId::new("edit");
    let input = "{\"new_text\":\"".to_owned() + &"x".repeat(80_000) + "\"}";
    let content = vec![ToolCallContent::Diff(avcode_events::Diff {
        path: "file".into(),
        old_text: Some("old".into()),
        new_text: "x".repeat(80_000),
        operation: None,
        unified_patch: None,
    })];
    let mut call = ToolCall::new(id.clone(), "Edit", ToolKind::Edit);
    call.raw_input = Some(input.clone());
    call.content = content.clone();
    let script = Script::new()
        .emit(Duration::ZERO, ThreadEvent::ToolCall(call))
        .ask_permission(
            Duration::ZERO,
            id.clone(),
            vec![PermissionOption {
                id: PermissionOptionId::new("allow"),
                label: "Allow".into(),
                kind: PermissionOptionKind::AllowOnce,
            }],
        );
    let (engine, mut events) = start(config(&path).script("large edit", script)).unwrap();
    let (thread, _) = create(&engine, &mut events, 1, "large edit", None).await;
    prompt(&engine, &thread, "Edit this file.");
    let mut seq = None;
    loop {
        match next(&mut events).await {
            EngineEvent::Thread {
                entry:
                    ThreadLogEntry {
                        event: ThreadEvent::ToolCall(call),
                        seq: at,
                        ..
                    },
                ..
            } if call.id == id => {
                assert_eq!(call.payload.raw_input_at, Some(at));
                assert_eq!(call.payload.content_at, Some(at));
                assert!(call.raw_input.is_none());
                seq = Some(at);
            }
            EngineEvent::Thread {
                entry:
                    ThreadLogEntry {
                        event: ThreadEvent::PermissionRequest { tool_call, .. },
                        ..
                    },
                ..
            } if tool_call == id => break,
            EngineEvent::Thread {
                entry:
                    ThreadLogEntry {
                        event: ThreadEvent::TurnEnd { .. },
                        ..
                    },
                ..
            } => panic!("permission did not wait"),
            _ => {}
        }
    }
    let seq = seq.unwrap();
    engine
        .send(Command::ReadToolContent {
            thread,
            seq,
            request: RequestId(91),
        })
        .unwrap();
    assert!(matches!(next(&mut events).await, EngineEvent::ToolContent {
        request: RequestId(91), content: Some(actual), raw_input: Some(raw), ..
    } if actual == content && raw == input));
}

#[tokio::test]
async fn reopening_records_an_unreported_tool_result_without_claiming_a_stop() {
    use avcode_events::ToolStatus;

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.sqlite");
    let tool = ToolCallId::new("open");
    let script = Script::new()
        .emit(
            Duration::ZERO,
            ThreadEvent::ToolCall(ToolCall::new(tool.clone(), "Read", ToolKind::Read)),
        )
        .ask_permission(
            Duration::ZERO,
            tool.clone(),
            vec![PermissionOption {
                id: PermissionOptionId::new("allow"),
                label: "Allow".into(),
                kind: PermissionOptionKind::AllowOnce,
            }],
        );
    let (engine, mut events) = start(config(&path).script("waiting", script)).unwrap();
    let (thread, _) = create(&engine, &mut events, 1, "waiting", None).await;
    prompt(&engine, &thread, "Read a file.");
    loop {
        match live(&mut events, &thread).await.event {
            ThreadEvent::PermissionRequest { .. } => break,
            ThreadEvent::TurnEnd { .. } => panic!("expected an unfinished turn"),
            _ => {}
        }
    }
    drop(engine);
    let (engine, mut events) = start(config(&path)).unwrap();
    let log = pages(&engine, &mut events, &thread, None).await;
    assert!(matches!(&log[log.len()-2..], [
        ThreadLogEntry { event: ThreadEvent::ToolCallUpdate(update), .. },
        ThreadLogEntry { event: ThreadEvent::TurnEnd { reason: StopReason::Interrupted, .. }, .. },
    ] if update.id == tool && update.status == Some(ToolStatus::Unresolved)));
}

#[tokio::test]
async fn a_wide_refusal_retracts_the_same_items_live_and_after_paged_reopening() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("threads.sqlite");
    // The address shape and count produced by one Claude message with 300 blocks.
    // Escaped characters also exercise the encoded entry cap.
    let ids: Vec<_> = (0..300)
        .map(|index| format!("1000:{}:{index}", "x".repeat(999) + "\n"))
        .collect();
    let mut script = Script::new();
    for id in &ids {
        script = script
            .emit(Duration::ZERO, ThreadEvent::MessageItem { id: id.clone() })
            .emit(
                Duration::ZERO,
                ThreadEvent::MessageChunk {
                    text: "withdrawn".into(),
                },
            );
    }
    script = script.emit(
        Duration::ZERO,
        ThreadEvent::ModelRefusalRetried {
            retracted: ids.clone(),
            continued: false,
        },
    );
    let (engine, mut events) = start(config(&path).script("refusal", script)).unwrap();
    let (thread, _) = create(&engine, &mut events, 1, "refusal", None).await;
    prompt(&engine, &thread, "Show the answer.");
    let live = turn(&mut events, &thread).await;
    drop(engine);

    let (engine, mut events) = start(config(&path)).unwrap();
    let reopened = pages(&engine, &mut events, &thread, None).await;
    let retracted = |entries: &[ThreadLogEntry]| -> Vec<String> {
        entries
            .iter()
            .flat_map(|entry| match &entry.event {
                ThreadEvent::ModelRefusalRetried { retracted, .. } => retracted.clone(),
                _ => Vec::new(),
            })
            .collect()
    };
    assert_eq!(
        retracted(&live).len(),
        ids.len(),
        "live publishes every retraction"
    );
    assert_eq!(
        retracted(&reopened).len(),
        ids.len(),
        "cold paged replay retracts every old item"
    );
    let notices = reopened
        .iter()
        .filter(|entry| {
            matches!(
                entry.event,
                ThreadEvent::ModelRefusalRetried {
                    continued: false,
                    ..
                }
            )
        })
        .count();
    assert_eq!(notices, 1);
    assert_eq!(retracted(&reopened), ids);
    assert_eq!(&reopened[1..], live);
}
