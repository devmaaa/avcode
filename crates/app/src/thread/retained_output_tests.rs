use avcode_events::{EngineMessageSource, ToolCallContent, ToolKind, ToolStatus};

use super::*;

fn log(events: impl IntoIterator<Item = ThreadEvent>) -> Vec<ThreadLogEntry> {
    events
        .into_iter()
        .enumerate()
        .map(|(index, event)| ThreadLogEntry {
            seq: Seq(index as u64 + 1),
            time_ms: 100 + index as u64 * 10,
            event,
        })
        .collect()
}

fn chunk(text: &str) -> ThreadEvent {
    ThreadEvent::MessageChunk { text: text.into() }
}

fn prompt() -> ThreadEvent {
    ThreadEvent::UserMessage {
        text: "Review the log.".into(),
    }
}

fn end() -> ThreadEvent {
    ThreadEvent::TurnEnd {
        failure: None,
        reason: StopReason::Completed,
        detail: None,
        stop_origin: None,
    }
}

fn turn_context(folder: &str, model: Option<&str>) -> ThreadEvent {
    ThreadEvent::TurnContext {
        working_directory: Some(folder.into()),
        model: model.map(str::to_owned),
    }
}

#[test]
fn overlapping_replay_skips_duplicate_sequences_and_retains_identical_chunks() {
    let entries = log(std::iter::once(prompt())
        .chain((0..2100).map(|_| chunk("🦀")))
        .chain([end()]));
    let mut live = Thread::new(ThreadId::new("thread"));
    for entry in &entries[..700] {
        live.apply(entry);
    }
    assert_eq!(
        live.apply(&entries[1000]),
        Applied::Gap {
            after: Some(Seq(700))
        }
    );
    for page in entries[530..].chunks(128) {
        for entry in page {
            live.apply(entry);
        }
    }
    assert!(matches!(&live.items()[1], Item::Message { text } if *text == "🦀".repeat(2100)));
    assert_eq!(live.last_seq(), entries.last().map(|entry| entry.seq));
    assert!(!live.turn_running());
}

#[test]
fn disjoint_early_tool_fields_take_precedence_over_a_late_announcement() {
    let id = ToolCallId::new("edit");
    let mut announcement = ToolCall::new(id.clone(), "Edit", ToolKind::Edit);
    let latest = vec![ToolCallContent::Text {
        text: "New result".into(),
    }];
    announcement.content = vec![ToolCallContent::Text {
        text: "Old result".into(),
    }];
    let mut input = ToolCallUpdate::new(id.clone());
    input.raw_input = Some(r#"{"path":"changes.txt"}"#.into());
    let events = log([
        prompt(),
        ThreadEvent::ToolCallUpdate(input.clone()),
        ThreadEvent::ToolCallUpdate(
            ToolCallUpdate::new(id.clone())
                .content(latest.clone())
                .status(ToolStatus::Completed),
        ),
        ThreadEvent::ToolCall(announcement),
        ThreadEvent::ToolCallUpdate(ToolCallUpdate::new(id).status(ToolStatus::Pending)),
        end(),
    ]);
    let mut thread = Thread::new(ThreadId::new("thread"));
    for entry in &events {
        thread.apply(entry);
    }
    let [Item::User { .. }, Item::Tool(call)] = thread.items() else {
        panic!("expected one tool call");
    };
    assert_eq!(call.raw_input, input.raw_input);
    assert_eq!(call.content, latest);
    assert_eq!(call.status, ToolStatus::Completed);
}

#[test]
fn each_meta_line_uses_its_own_turn_even_after_rebind_and_wakes() {
    let wake = || ThreadEvent::EngineMessage {
        text: "A delegated thread returned.".into(),
        source: EngineMessageSource::Unknown,
    };
    let events = log([
        prompt(),
        turn_context("/old", Some("reported-a")),
        chunk("First"),
        end(),
        ThreadEvent::WorkingFolderRebound {
            working_directory: "/new".into(),
        },
        ThreadEvent::HarnessSessionReset,
        wake(),
        turn_context("/new", None),
        chunk("Wake"),
        end(),
        wake(),
        turn_context("/new", Some("reported-b")),
        chunk("Later wake"),
        ThreadEvent::ThreadModelReported {
            model: "reported-c".into(),
        },
        ThreadEvent::Plan { entries: vec![] },
        chunk("Continued"),
        end(),
    ]);
    let mut thread = Thread::new(ThreadId::new("thread"));
    for entry in &events {
        thread.apply(entry);
    }
    let metadata: Vec<_> = thread
        .items()
        .iter()
        .enumerate()
        .filter_map(|(index, _)| {
            let meta = thread.reply_metadata(index)?;
            Some((
                meta.model.as_deref(),
                meta.working_directory.as_deref(),
                meta.duration_ms,
            ))
        })
        .collect();
    assert_eq!(
        metadata,
        [
            (Some("reported-a"), Some("/old"), Some(30)),
            (None, Some("/new"), Some(30)),
            (Some("reported-c"), Some("/new"), Some(60)),
        ]
    );
}

#[test]
fn corrected_reply_replaces_the_target_and_keeps_the_intervening_tool() {
    let entries = log([
        prompt(),
        ThreadEvent::MessageItem {
            id: "answer-a".into(),
        },
        chunk("Keep foo"),
        ThreadEvent::ToolCall(ToolCall::new(
            ToolCallId::new("tool"),
            "Inspect",
            ToolKind::Read,
        )),
        ThreadEvent::MessageItem {
            id: "answer-b".into(),
        },
        chunk("Newer answer"),
        ThreadEvent::MessageCorrected {
            id: "answer-a".into(),
            text: "Keep bar".into(),
            continued: false,
        },
        end(),
    ]);
    let mut thread = Thread::new(ThreadId::new("thread"));
    for entry in &entries {
        thread.apply(entry);
    }
    assert!(matches!(thread.items(), [
        Item::User { .. }, Item::Message { text: first }, Item::Tool(_), Item::Message { text: second },
    ] if first == "Keep bar" && second == "Newer answer"));
    let markdown = crate::thread_markdown::thread("Review", thread.items());
    assert!(markdown.contains("Keep bar") && !markdown.contains("Keep foo"));
}

#[test]
fn a_hundred_history_pages_keep_the_same_entries_with_live_work_interleaved() {
    use avcode_events::ThreadLogPage;
    let events = log((0..100).flat_map(|_| [prompt(), chunk("Reply."), end()]));
    let mut archive = replay::Window::default();
    let mut second = Thread::new(ThreadId::new("other"));
    for (index, entries) in events.chunks(3).rev().enumerate() {
        archive.prepend(ThreadLogPage {
            entries: entries.to_vec(),
            older_before: Some(entries[0].seq),
            turn_started_before: None,
            turn_open_after: None,
            gaps: vec![],
        });
        second.apply(&ThreadLogEntry {
            seq: Seq(index as u64 + 1),
            time_ms: 0,
            event: chunk("Other"),
        });
    }
    let newest = ThreadLogEntry {
        seq: events.last().unwrap().seq.next(),
        time_ms: 4000,
        event: prompt(),
    };
    archive.push(&newest);
    let mut replayed = Thread::new(ThreadId::new("thread"));
    archive.replay(&mut replayed);
    let mut live = Thread::new(ThreadId::new("thread"));
    for entry in events.iter().chain([&newest]) {
        live.apply(entry);
    }
    assert_eq!(replayed.items(), live.items());
    assert_eq!(replayed.last_seq(), live.last_seq());
    assert_eq!(replayed.turn_running(), live.turn_running());
    assert!(matches!(second.items(), [Item::Message { text }] if *text == "Other".repeat(100)));
}

#[test]
fn a_plan_draft_and_checklist_replay_independently() {
    let id = ToolCallId::new("plan");
    let draft = |text: &str| ThreadEvent::ProposedPlanChunk {
        id: id.clone(),
        text: text.into(),
    };
    let call = ThreadEvent::ToolCall(ToolCall::new(id.clone(), "Proposed plan", ToolKind::Think));
    let entries = log([
        prompt(),
        call,
        draft("First"),
        ThreadEvent::Plan { entries: vec![] },
        draft(" draft"),
        ThreadEvent::ToolCallUpdate(
            ToolCallUpdate::new(id.clone())
                .status(ToolStatus::Completed)
                .content(vec![ToolCallContent::Text {
                    text: "Final plan".into(),
                }]),
        ),
        end(),
    ]);
    let mut thread = Thread::new(ThreadId::new("thread"));
    for entry in &entries[..5] {
        thread.apply(entry);
    }
    assert!(matches!(&thread.items()[1], Item::Tool(call)
        if call.content == [ToolCallContent::Text { text: "First draft".into() }]));
    for entry in &entries[5..] {
        thread.apply(entry);
    }
    assert!(
        matches!(thread.items(), [Item::User {..}, Item::Tool(call), Item::Plan(steps)]
        if steps.is_empty() && call.content == [ToolCallContent::Text { text: "Final plan".into() }])
    );
}

#[test]
fn refusing_a_reply_keeps_the_completed_tool_and_accepts_new_text() {
    let mut tool = ToolCall::new(ToolCallId::new("tool"), "Inspect", ToolKind::Read);
    tool.status = ToolStatus::Completed;
    tool.raw_output = Some(r#"{"answer":"kept"}"#.into());
    let entries = log([
        prompt(),
        ThreadEvent::MessageItem {
            id: "retracted".into(),
        },
        chunk("Superseded text"),
        ThreadEvent::ToolCall(tool),
        ThreadEvent::MessageItem {
            id: "second".into(),
        },
        chunk("Second superseded"),
        ThreadEvent::ModelRefusalRetried {
            retracted: vec!["retracted".into()],
            continued: false,
        },
        // A long retraction continues in another entry under one notice.
        ThreadEvent::ModelRefusalRetried {
            retracted: vec!["second".into()],
            continued: true,
        },
        ThreadEvent::MessageItem { id: "retry".into() },
        chunk("Final text"),
        end(),
    ]);
    let mut thread = Thread::new(ThreadId::new("thread"));
    for entry in &entries {
        thread.apply(entry);
    }
    let copied = crate::thread_markdown::thread("Review", thread.items());
    assert!(copied.contains("withdrew its first answer") && copied.contains("Final text"));
    assert!(copied.contains("Raw output") && copied.contains(r#"{"answer":"kept"}"#));
    assert!(!copied.contains("Superseded text") && !copied.contains("Second superseded"));
    assert_eq!(copied.matches("withdrew its first answer").count(), 1);
    let withdrawn: Vec<_> = thread
        .items()
        .iter()
        .filter_map(|item| match item {
            Item::WithdrawnMessage { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(withdrawn, ["Superseded text", "Second superseded"]);
}

#[test]
fn a_partial_turn_uses_reported_context_without_guessing_its_duration() {
    use avcode_events::ThreadLogPage;
    let mut entries = log([
        prompt(),
        turn_context("/repo", Some("reported")),
        chunk("Answer"),
        end(),
    ]);
    entries.remove(0);
    let mut window = replay::Window::default();
    window.prepend(ThreadLogPage {
        entries,
        older_before: Some(Seq(2)),
        turn_started_before: Some(Seq(1)),
        turn_open_after: None,
        gaps: Vec::new(),
    });
    let mut thread = Thread::new(ThreadId::new("thread"));
    window.replay(&mut thread);
    let metadata = thread.reply_metadata(1).unwrap();
    assert_eq!(metadata.model.as_deref(), Some("reported"));
    assert_eq!(metadata.working_directory.as_deref(), Some("/repo"));
    assert_eq!(metadata.duration_ms, None);
}

#[test]
fn a_replacement_starts_a_new_text_revision_and_an_append_keeps_it() {
    let mut thread = Thread::new(ThreadId::new("thread"));
    let long = format!("{}x\n", "a".repeat(49_152));
    let mut corrected = long.clone();
    corrected.replace_range(24_575..24_577, "é");
    for entry in &log([
        prompt(),
        ThreadEvent::MessageItem {
            id: "answer".into(),
        },
        chunk(&long),
    ]) {
        thread.apply(entry);
    }
    let row = thread.items().len() - 1;
    assert_eq!(thread.text_revision(row), 0);
    thread.apply(&ThreadLogEntry {
        seq: Seq(4),
        time_ms: 200,
        event: ThreadEvent::MessageCorrected {
            id: "answer".into(),
            text: corrected.clone(),
            continued: false,
        },
    });
    assert_eq!(thread.text_revision(row), 1);
    assert!(matches!(&thread.items()[row], Item::Message { text } if *text == corrected));
    thread.apply(&ThreadLogEntry {
        seq: Seq(5),
        time_ms: 210,
        event: ThreadEvent::MessageCorrected {
            id: "answer".into(),
            text: "more".into(),
            continued: true,
        },
    });
    assert_eq!(thread.text_revision(row), 1);
}

#[test]
fn a_tool_content_change_starts_a_new_revision_and_a_status_change_does_not() {
    let mut call = ToolCall::new(ToolCallId::new("edit"), "Edit", ToolKind::Edit);
    call.payload.content_at = Some(Seq(3));
    let content = |text: &str| {
        let mut update = ToolCallUpdate::new(ToolCallId::new("edit"));
        update.content = Some(vec![ToolCallContent::Text { text: text.into() }]);
        update
    };
    let mut status = ToolCallUpdate::new(ToolCallId::new("edit"));
    status.status = Some(ToolStatus::Completed);
    let entries = log([
        prompt(),
        ThreadEvent::ToolCall(call),
        ThreadEvent::ToolCallUpdate(status),
    ]);
    let mut thread = Thread::new(ThreadId::new("thread"));
    for entry in &entries {
        thread.apply(entry);
    }
    let tool = thread.saved_content_item(Seq(3)).unwrap_or_default();
    assert!(matches!(thread.items()[tool], Item::Tool(_)));
    assert_eq!(thread.text_revision(tool), 0);
    thread.apply(&ThreadLogEntry {
        seq: Seq(4),
        time_ms: 0,
        event: ThreadEvent::ToolCallUpdate(content("replaced")),
    });
    assert_eq!(thread.text_revision(tool), 1);
    assert_eq!(thread.saved_content_item(Seq(4)), None);
}
