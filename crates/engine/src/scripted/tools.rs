use std::time::Duration;

use avcode_events::{
    Diff, Location, SubagentStatus, ThreadEvent, ToolCall, ToolCallContent, ToolCallId,
    ToolCallUpdate, ToolKind, ToolStatus,
};

use super::Script;
use super::catalogue::{message, plan, subagent};

const TICK: Duration = Duration::from_millis(140);

pub(super) fn script() -> Script {
    use ToolKind::*;

    let mut script = Script::new().emit(TICK, plan(0));
    for (kind, title, paths, content) in [
        (
            Read,
            "Read the thread log",
            vec![("src/thread_log.rs", Some(48))],
            text("`read_after` returns an ordered tail of the thread log."),
        ),
        (
            Search,
            "Find callers of read_after",
            vec![
                ("src/thread_task.rs", Some(116)),
                ("tests/replay.rs", Some(42)),
            ],
            text("Found **two callers** in the engine and test suite."),
        ),
        (
            Edit,
            "Update the replay assertion",
            vec![("tests/replay.rs", Some(41))],
            diff(),
        ),
        (
            Move,
            "Move an outdated fixture",
            vec![("tests/old.jsonl", None), ("tests/archive/old.jsonl", None)],
            text("Moved the old fixture into the archive."),
        ),
        (
            Delete,
            "Remove a generated log",
            vec![("target/replay.log", None)],
            text("Removed the generated file."),
        ),
        (
            Think,
            "Review the sequence checks",
            vec![],
            text("Check the next position after the replay boundary."),
        ),
        (
            Fetch,
            "Fetch project notes",
            vec![],
            text(
                "Prepared result from `https://example.com/replay`.\n\nThe notes describe numbered entries.",
            ),
        ),
        (
            Other,
            "Validate the fixture manifest",
            vec![],
            text("The manifest lists six recorded cases."),
        ),
        (Execute, "cargo test -p avcode-engine", vec![], terminal()),
    ] {
        let id = ToolCallId::new(format!("tour-{kind:?}"));
        let call = ToolCall {
            locations: paths
                .into_iter()
                .map(|(path, line)| Location {
                    path: path.into(),
                    line,
                })
                .collect(),
            ..ToolCall::new(id, title, kind)
        };
        if kind == Edit {
            script = script.emit(TICK, plan(1));
        }
        if kind == Execute {
            script = script.emit(TICK, plan(2));
        }
        script = lifecycle(script, call, content, ToolStatus::Completed);
    }
    script = lifecycle(
        script,
        ToolCall::new(ToolCallId::new("unreadable"), "Read missing fixture", Read),
        text("The fixture `tests/fixtures/missing.jsonl` does not exist."),
        ToolStatus::Failed,
    );
    script
        .emit(TICK, subagent(SubagentStatus::Started))
        .emit(TICK, subagent(SubagentStatus::Running))
        .emit(TICK, subagent(SubagentStatus::Completed))
        .emit(TICK, plan(3))
        .emit(TICK, ThreadEvent::Unknown)
        .emit(
            TICK,
            message("The replay checks passed. The missing fixture is listed above."),
        )
}

fn lifecycle(
    script: Script,
    call: ToolCall,
    content: ToolCallContent,
    status: ToolStatus,
) -> Script {
    let id = call.id.clone();
    script
        .emit(TICK, ThreadEvent::ToolCall(call))
        .emit(
            TICK,
            ThreadEvent::ToolCallUpdate(
                ToolCallUpdate::new(id.clone()).status(ToolStatus::InProgress),
            ),
        )
        .emit(
            TICK,
            ThreadEvent::ToolCallUpdate(
                ToolCallUpdate::new(id)
                    .status(status)
                    .content(vec![content]),
            ),
        )
}

fn text(text: &str) -> ToolCallContent {
    ToolCallContent::Text { text: text.into() }
}

fn diff() -> ToolCallContent {
    ToolCallContent::Diff(Diff {
        operation: None,
        unified_patch: None,
        path: "tests/replay.rs".into(),
        old_text: Some("fn replay_continues() {\n    let entry = replay.last().unwrap();\n    assert_eq!(entry.seq, Seq(2));\n}\n".into()),
        new_text: "fn replay_continues() {\n    let entry = replay.last().expect(\"replayed entry\");\n    assert_eq!(entry.seq, Seq(3));\n    assert_eq!(live.seq, entry.seq.next());\n}\n".into(),
    })
}

fn terminal() -> ToolCallContent {
    use std::fmt::Write as _;
    let mut output = String::from(
        "    Finished test profile\n     Running tests/replay.rs\n\nrunning 72 tests\n",
    );
    for n in 1..=72 {
        let _ = writeln!(output, "test replay::returns_ordered_entries_{n:02} ... ok");
    }
    output.push_str("\ntest result: ok. 72 passed; 0 failed; finished in 0.04s");
    ToolCallContent::Terminal {
        exit_code: None,
        output,
    }
}
