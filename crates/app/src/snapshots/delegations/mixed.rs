//! A long turn with everything at once: the agent's text, a group of tool
//! calls with a failure and terminal output, a group of native subagents, a
//! delegated thread asking to start and its permission request. It tests the
//! hierarchy: the answer stays the loudest thing on the screen.

use std::time::{SystemTime, UNIX_EPOCH};

use avcode_events::{
    EngineEvent, SubagentStatus, ThreadEvent, ThreadLogEntry, ToolCall, ToolCallContent,
    ToolCallId, ToolKind, ToolStatus,
};

use crate::snapshots::{Fixture, Result};

/// Add the turn's other work to a parent that waits on a delegated launch.
pub(super) fn show(fixture: &mut Fixture) -> Result<()> {
    let now = u64::try_from(SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis())?;
    let events = events();
    fixture.update(|view, window, cx| {
        let tab = view.active_tab().ok_or("Missing prepared thread")?;
        let mut seq = tab
            .copy
            .borrow()
            .last_seq()
            .map_or(avcode_events::Seq::FIRST, avcode_events::Seq::next);
        let thread = tab.info.id.clone();
        let batch = events
            .into_iter()
            .map(|event| {
                let entry = ThreadLogEntry {
                    seq,
                    time_ms: now,
                    event,
                };
                seq = seq.next();
                EngineEvent::Thread {
                    thread: thread.clone(),
                    entry,
                }
            })
            .collect();
        view.apply_batch(batch, window, cx);
        Ok::<_, Box<dyn std::error::Error>>(())
    })??;
    fixture.frame()?;
    Ok(())
}

fn events() -> Vec<ThreadEvent> {
    let mut read = call("read", "Read src/thread_log.rs", ToolKind::Read);
    read.status = ToolStatus::Completed;
    let mut test = call(
        "test",
        "cargo test -p avcode-engine replay",
        ToolKind::Execute,
    );
    test.status = ToolStatus::Completed;
    test.content.push(ToolCallContent::Terminal {
        exit_code: None,
        output: "running 12 tests\ntest replay::keeps_order ... ok\ntest result: ok. 12 passed; 0 failed\n"
            .into(),
    });
    let mut missing = call("missing", "Read fixtures/interrupted.jsonl", ToolKind::Read);
    missing.status = ToolStatus::Failed;
    vec![
        message("\n\nWhile the review waits, I read the log and ran the replay tests."),
        ThreadEvent::ToolCall(read),
        ThreadEvent::ToolCall(test),
        ThreadEvent::ToolCall(missing),
        message("\n\nThe interrupted fixture is missing, so I asked two helpers to look further."),
        ThreadEvent::ToolCall(call(
            "fixtures",
            "Trace the missing fixture",
            ToolKind::Other,
        )),
        subagent("fixtures", "Trace the missing fixture"),
        ThreadEvent::ToolCall(call("order", "Compare replay order", ToolKind::Other)),
        subagent("order", "Compare replay order"),
        message("\n\nThe log stays readable; the open question is how the child rejoins."),
    ]
}

fn call(id: &str, title: &str, kind: ToolKind) -> ToolCall {
    ToolCall::new(ToolCallId::new(id), title, kind)
}

fn subagent(id: &str, title: &str) -> ThreadEvent {
    ThreadEvent::Subagent {
        id: id.into(),
        title: Some(title.into()),
        status: SubagentStatus::Running,
        parent: None,
        tool_call: Some(ToolCallId::new(id)),
    }
}

fn message(text: &str) -> ThreadEvent {
    ThreadEvent::MessageChunk { text: text.into() }
}
