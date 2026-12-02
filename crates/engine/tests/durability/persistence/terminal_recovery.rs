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
