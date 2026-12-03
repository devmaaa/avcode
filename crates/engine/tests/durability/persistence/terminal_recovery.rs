use avcode_events::{NativeSubagentItem, ToolCallUpdate, ToolStatus};
use avcode_storage::TerminalCheckpoint;

use super::*;

#[tokio::test]
async fn restart_settles_the_latest_root_and_native_command_checkpoints() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.sqlite");
    let mut store = Store::open(&path).unwrap();
    let thread = seed_thread(&mut store, "open-terminal");
    let prefix: Vec<_> = [
        ThreadEvent::UserMessage {
            text: "Run two commands".into(),
        },
        command_started(None),
        command_started(Some("child")),
    ]
    .into_iter()
    .enumerate()
    .map(|(index, event)| ThreadLogEntry {
        seq: Seq(index as u64 + 1),
        time_ms: 1,
        event,
    })
    .collect();
    let older = [
        checkpoint(None, "early"),
        checkpoint(Some("child"), "early"),
    ];
    let latest = [
        checkpoint(None, "latest"),
        checkpoint(Some("child"), "latest"),
    ];
    let entries: Vec<_> = prefix.iter().map(|entry| (&thread, entry)).collect();
    let checkpoints: Vec<_> = older
        .iter()
        .chain(&latest)
        .map(|item| (&thread, item))
        .collect();
    store
        .append_with_checkpoints(&entries, &checkpoints)
        .unwrap();
    assert_eq!(store.read_after(&thread, None).unwrap(), prefix);
    assert_eq!(store.terminal_checkpoints(&thread).unwrap().len(), 2);
    drop(store);

    let (mut engine, mut events) = start(config(&path)).unwrap();
    let log = replay(&engine, &mut events, &thread, None).await;
    assert_eq!(&log[..prefix.len()], &prefix);
    for checkpoint in latest {
        let settled = log
            .iter()
            .find_map(|entry| match &entry.event {
                ThreadEvent::ToolCallUpdate(update) if checkpoint.native.is_none() => Some(update),
                ThreadEvent::NativeSubagentEntry {
                    id,
                    item: NativeSubagentItem::ToolCallUpdate(update),
                    ..
                } if checkpoint.native.as_ref() == Some(id) => Some(update),
                _ => None,
            })
            .unwrap();
        assert_eq!(
            settled,
            &ToolCallUpdate::new(checkpoint.tool)
                .status(ToolStatus::Unresolved)
                .content(checkpoint.content)
        );
    }
    assert!(matches!(
        log.last().unwrap().event,
        ThreadEvent::TurnEnd {
            reason: StopReason::Interrupted,
            ..
        }
    ));
    engine.shutdown();
    let store = Store::open(&path).unwrap();
    assert!(store.terminal_checkpoints(&thread).unwrap().is_empty());
}

fn command_started(native: Option<&str>) -> ThreadEvent {
    let mut call = ToolCall::new(
        ToolCallId::new("same-command-id"),
        "Run command",
        ToolKind::Execute,
    );
    call.status = ToolStatus::InProgress;
    match native {
        None => ThreadEvent::ToolCall(call),
        Some(id) => ThreadEvent::NativeSubagentEntry {
            id: id.into(),
            item: NativeSubagentItem::ToolCall(call),
            owning_turn_start: Some(Seq(1)),
        },
    }
}

fn checkpoint(native: Option<&str>, version: &str) -> TerminalCheckpoint {
    TerminalCheckpoint {
        native: native.map(str::to_owned),
        tool: ToolCallId::new("same-command-id"),
        before_seq: Seq(4),
        content: vec![
            ToolCallContent::Terminal {
                output: "head\n".into(),
                exit_code: None,
            },
            ToolCallContent::TerminalOmitted {
                omitted_bytes: 538_101,
            },
            ToolCallContent::Terminal {
                output: format!("{native:?}: {version} tail"),
                exit_code: None,
            },
        ],
    }
}

#[tokio::test]
async fn restart_recovers_a_background_checkpoint_between_turns() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.sqlite");
    let mut store = Store::open(&path).unwrap();
    let thread = seed_thread(&mut store, "background-terminal");
    let checkpoint = checkpoint(None, "background");
    let events = [
        ThreadEvent::UserMessage {
            text: "Run the command".into(),
        },
        command_started(None),
        ThreadEvent::ToolCallUpdate(
            ToolCallUpdate::new(checkpoint.tool.clone()).status(ToolStatus::Background),
        ),
        ThreadEvent::TurnEnd {
            reason: StopReason::Completed,
            failure: None,
            detail: None,
            stop_origin: None,
        },
    ];
    let log: Vec<_> = events
        .into_iter()
        .enumerate()
        .map(|(index, event)| ThreadLogEntry {
            seq: Seq(index as u64 + 1),
            time_ms: 1,
            event,
        })
        .collect();
    let entries: Vec<_> = log.iter().map(|entry| (&thread, entry)).collect();
    store
        .append_with_checkpoints(&entries, &[(&thread, &checkpoint)])
        .unwrap();
    drop(store);

    let (engine, mut events) = start(config(&path)).unwrap();
    let repaired = replay(&engine, &mut events, &thread, None).await;
    assert_eq!(&repaired[..log.len()], &log);
    assert_eq!(
        repaired[log.len()].event,
        ThreadEvent::ToolCallUpdate(
            ToolCallUpdate::new(checkpoint.tool)
                .status(ToolStatus::Unresolved)
                .content(checkpoint.content)
        )
    );
}

#[tokio::test]
async fn restart_does_not_reopen_a_finished_tool_with_a_stale_checkpoint() {
    for idle in [false, true] {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("threads.sqlite");
        let mut store = Store::open(&path).unwrap();
        let thread = seed_thread(&mut store, "finished-terminal");
        let stale = checkpoint(None, "stale");
        let mut native_stale = checkpoint(Some("closed-child"), "stale native");
        let mut events = vec![
            ThreadEvent::UserMessage {
                text: "Run the command".into(),
            },
            command_started(None),
            ThreadEvent::ToolCallUpdate(
                ToolCallUpdate::new(stale.tool.clone()).status(ToolStatus::Completed),
            ),
            command_started(Some("closed-child")),
            ThreadEvent::NativeSubagentEntry {
                id: "closed-child".into(),
                item: NativeSubagentItem::ToolCallUpdate(
                    ToolCallUpdate::new(native_stale.tool.clone()).status(ToolStatus::Completed),
                ),
                owning_turn_start: Some(Seq(1)),
            },
        ];
        if idle {
            events.push(ThreadEvent::TurnEnd {
                reason: StopReason::Completed,
                failure: None,
                detail: None,
                stop_origin: None,
            });
        }
        let log: Vec<_> = events
            .into_iter()
            .enumerate()
            .map(|(index, event)| ThreadLogEntry {
                seq: Seq(index as u64 + 1),
                time_ms: 1,
                event,
            })
            .collect();
        let entries: Vec<_> = log.iter().map(|entry| (&thread, entry)).collect();
        native_stale.before_seq = log.last().unwrap().seq.next();
        store
            .append_with_checkpoints(&entries, &[(&thread, &stale), (&thread, &native_stale)])
            .unwrap();
        drop(store);

        let (engine, mut events) = start(config(&path)).unwrap();
        let repaired = replay(&engine, &mut events, &thread, None).await;
        assert_eq!(&repaired[..log.len()], &log);
        assert!(
            !repaired[log.len()..].iter().any(|entry| matches!(
                entry.event,
                ThreadEvent::ToolCallUpdate(_)
                    | ThreadEvent::NativeSubagentEntry {
                        item: NativeSubagentItem::ToolCallUpdate(_),
                        ..
                    }
            )),
            "idle={idle}: {repaired:?}"
        );
        drop(engine);
        let store = Store::open(&path).unwrap();
        assert!(store.terminal_checkpoints(&thread).unwrap().is_empty());
    }
}

#[test]
fn restart_logs_each_unusable_checkpoint_once_with_its_thread_and_tool() {
    use std::sync::Mutex;

    const THREAD: &str = "checkpoint-log-test";
    struct Warnings(Mutex<Vec<String>>);
    impl log::Log for Warnings {
        fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
            metadata.level() == log::Level::Warn
        }

        fn log(&self, record: &log::Record<'_>) {
            let text = record.args().to_string();
            if self.enabled(record.metadata()) && text.starts_with(&format!("thread {THREAD}:")) {
                self.0.lock().unwrap().push(text);
            }
        }

        fn flush(&self) {}
    }
    static WARNINGS: Warnings = Warnings(Mutex::new(Vec::new()));

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("threads.sqlite");
    let mut store = Store::open(&path).unwrap();
    seed_thread(&mut store, THREAD);
    drop(store);
    let raw = Connection::open(&path).unwrap();
    raw.execute(
        "INSERT INTO terminal_checkpoints (thread_id, scope, tool_id, before_seq, content)
         VALUES (?1, '', 'malformed', 1, 'never log this saved output'),
                (?1, '', 'oversized', 1, printf('%.*c', 262145, 'x')),
                (?1, '', 'closed', 1, '[]')",
        [THREAD],
    )
    .unwrap();
    drop(raw);

    log::set_logger(&WARNINGS).unwrap();
    log::set_max_level(log::LevelFilter::Warn);
    drop(start(config(&path)).unwrap());
    let warnings = WARNINGS.0.lock().unwrap();
    assert_eq!(warnings.len(), 3, "{warnings:?}");
    for (tool, reason) in [
        ("malformed", "could not be decoded"),
        ("oversized", "exceeds the saved size limit"),
        ("closed", "is not open"),
    ] {
        assert_eq!(
            warnings
                .iter()
                .filter(|line| line.contains(tool) && line.contains(reason))
                .count(),
            1
        );
    }
    assert!(
        warnings
            .iter()
            .all(|line| !line.contains("never log this saved output"))
    );
}

#[tokio::test]
async fn restart_closes_native_commands_left_open_between_turns() {
    use avcode_events::{NativeTimelineGapReason, SubagentStatus};

    for (driver, with_checkpoint, migrate) in [
        (DriverSpec::Claude, true, false),
        (DriverSpec::Antigravity, true, false),
        (DriverSpec::Claude, false, true),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("threads.sqlite");
        let mut store = Store::open(&path).unwrap();
        let mut record = new_record("native-between-turns");
        record.info.driver = driver;
        store.create_thread(&record).unwrap();
        let thread = record.info.id;
        let native = "child";
        let events = [
            ThreadEvent::UserMessage {
                text: "Run a command".into(),
            },
            ThreadEvent::Subagent {
                id: native.into(),
                status: SubagentStatus::Running,
                title: Some("Child".into()),
                tool_call: None,
                parent: None,
            },
            command_started(Some(native)),
            ThreadEvent::NativeWorkContinues {
                ids: vec![native.into()],
            },
            ThreadEvent::TurnEnd {
                reason: StopReason::Completed,
                failure: None,
                detail: None,
                stop_origin: None,
            },
        ];
        let prefix: Vec<_> = events
            .into_iter()
            .enumerate()
            .map(|(index, event)| ThreadLogEntry {
                seq: Seq(index as u64 + 1),
                time_ms: 1,
                event,
            })
            .collect();
        let mut checkpoint = checkpoint(Some(native), "between turns");
        checkpoint.before_seq = Seq(5);
        let entries: Vec<_> = prefix.iter().map(|entry| (&thread, entry)).collect();
        let checkpoints: Vec<_> = with_checkpoint
            .then_some((&thread, &checkpoint))
            .into_iter()
            .collect();
        store
            .append_with_checkpoints(&entries, &checkpoints)
            .unwrap();
        drop(store);

        if migrate {
            rewind_native_work_schema(&path);
        }
        let (mut engine, mut events) = start(config(&path)).unwrap();
        let repaired = replay(&engine, &mut events, &thread, None).await;
        assert_eq!(&repaired[..prefix.len()], &prefix);
        let mut update = ToolCallUpdate::new(checkpoint.tool).status(ToolStatus::Unresolved);
        update.content = with_checkpoint.then_some(checkpoint.content);
        let tail: Vec<_> = repaired[prefix.len()..]
            .iter()
            .map(|entry| &entry.event)
            .collect();
        assert_eq!(
            tail,
            [
                &ThreadEvent::NativeSubagentEntry {
                    id: native.into(),
                    item: NativeSubagentItem::ToolCallUpdate(update),
                    owning_turn_start: None
                },
                &ThreadEvent::NativeTimelineGap {
                    id: native.into(),
                    reason: NativeTimelineGapReason::DriverDisconnected
                },
            ]
        );
        engine.shutdown();
        let store = Store::open(&path).unwrap();
        assert!(store.terminal_checkpoints(&thread).unwrap().is_empty());
        assert!(
            store
                .native_restart_work(&thread)
                .unwrap()
                .scopes
                .is_empty()
        );
        assert!(store.native_restart_work(&thread).unwrap().tools.is_empty());
        drop(store);
        let (mut engine, mut events) = start(config(&path)).unwrap();
        assert_eq!(replay(&engine, &mut events, &thread, None).await, repaired);
        engine.shutdown();
    }
}

fn rewind_native_work_schema(path: &Path) {
    Connection::open(path)
        .unwrap()
        .execute_batch(concat!(
            include_str!("../../../../storage/tests/rewind_control.sql"),
            "DROP TABLE oversized_native_entries;
             DROP TABLE native_restart_work;
             PRAGMA user_version = 17;"
        ))
        .unwrap();
}
