//! Prepared log scenes showing interleaved activity and incomplete timelines.

use std::time::{SystemTime, UNIX_EPOCH};

use avcode_events::{
    Diff, EngineEvent, Location, NativeSubagentItem, PermissionId, PermissionOption,
    PermissionOptionId, PermissionOptionKind, Seq, StopReason, SubagentStatus, ThreadEvent,
    ThreadLogEntry, ToolCall, ToolCallContent, ToolCallId, ToolCallUpdate, ToolKind, ToolStatus,
};
use gpui_kit::SharedString;

use crate::snapshots::{Fixture, Result};

pub(super) fn show(scene: &str, fixture: &mut Fixture) -> Result<()> {
    let mut events = parallel();
    match scene {
        "native-waiting" | "native-open-waiting" => {
            events.pop();
            events.extend(waiting());
        }
        "native-failed" => events.extend(failed()),
        "native-nested" => events.extend(nested()),
        "native-open-settled" => events.extend(settled()),
        "native-open-interrupted" => events.push(ThreadEvent::TurnEnd {
            failure: None,
            reason: StopReason::Interrupted,
            detail: None,
            stop_origin: None,
        }),
        "native-partial" => events.push(child(
            "partial",
            "The remaining notes cover replay ordering.",
        )),
        _ => {}
    }
    apply(fixture, events)?;
    fixture.frame()?;
    match scene {
        "native-open-working" => open(fixture, "tests"),
        "native-open-waiting" => fixture.click("permission-show-native"),
        "native-open-interrupted" => {
            let thread = fixture
                .read(|view| view.active_tab().map(|tab| tab.info.id.clone()))
                .ok_or("no fixture thread")?;
            fixture.update(|view, window, cx| view.open_native(&thread, "tests", None, window, cx))
        }
        "native-open-settled" => {
            let thread = fixture
                .read(|view| view.active_tab().map(|tab| tab.info.id.clone()))
                .ok_or("no fixture thread")?;
            fixture
                .update(|view, window, cx| view.open_native(&thread, "tests", None, window, cx))?;
            fixture.update(|view, window, cx| {
                if window.viewport_size().width > crate::theme::MIN_WIDTH {
                    view.toggle_native_item(&thread, "tests", 0, true, cx);
                }
                view.toggle_native_item(&thread, "tests", 3, true, cx);
                view.toggle_native_item(&thread, "tests", 3, false, cx);
            })
        }
        "native-partial" => open(fixture, "partial"),
        _ => Ok(()),
    }
}

fn open(fixture: &mut Fixture, id: &str) -> Result<()> {
    fixture.click(SharedString::from(format!("native-card-{id}")))
}

pub(super) fn history(fixture: &mut Fixture) -> Result<()> {
    let mut events = Vec::new();
    for _ in 0..8 {
        events.extend([
            prompt("What happened in the previous build?"),
            message("The previous build passed."),
            done(),
        ]);
    }
    events.extend(parallel());
    events.push(done());
    for _ in 0..5 {
        events.extend([
            prompt("What about the next build?"),
            message("I’ll check the build configuration."),
            done(),
        ]);
    }
    apply(fixture, events)?;
    fixture.frame()?;
    Ok(())
}

fn apply(fixture: &mut Fixture, events: Vec<ThreadEvent>) -> Result<()> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?;
    let now = u64::try_from(now.as_millis())?;
    fixture.update(|view, window, cx| {
        let tab = view.active_tab().ok_or("Missing prepared thread")?;
        let mut seq = tab.copy.borrow().last_seq().map_or(Seq::FIRST, Seq::next);
        let thread = tab.info.id.clone();
        let start = now.saturating_sub(events.len() as u64 * 1000);
        let batch = events
            .into_iter()
            .enumerate()
            .map(|(i, event)| {
                let entry = ThreadLogEntry {
                    seq,
                    time_ms: start + 1000 * i as u64,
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
        Ok(())
    })?
}

fn parallel() -> Vec<ThreadEvent> {
    let mut read = ToolCall::new(ToolCallId::new("read"), "Read replay tests", ToolKind::Read);
    read.status = ToolStatus::InProgress;
    vec![
        prompt("Check our replay tests and build settings."),
        message("I’ll review the two areas in parallel."),
        launch("tests", "Review replay tests"),
        status(
            "tests",
            "Review replay tests",
            SubagentStatus::Running,
            None,
        ),
        native(
            "tests",
            NativeSubagentItem::ThoughtChunk {
                text: "Find the parts of replay that need coverage.".into(),
            },
        ),
        native("tests", NativeSubagentItem::ToolCall(read)),
        launch("build", "Check build settings"),
        status(
            "build",
            "Check build settings",
            SubagentStatus::Running,
            None,
        ),
        child(
            "build",
            "I’m comparing the build configuration and the CI job.",
        ),
        child(
            "tests",
            "The replay tests already cover **repeated events**. I’m checking what happens when a saved row is missing.",
        ),
        message("The configuration is consistent with CI."),
    ]
}

fn waiting() -> [ThreadEvent; 2] {
    let call = ToolCall::new(
        ToolCallId::new("build-check"),
        "Run the build check",
        ToolKind::Execute,
    );
    let tool_call = call.id.clone();
    [
        native("build", NativeSubagentItem::ToolCall(call)),
        ThreadEvent::PermissionRequest {
            target: None,
            id: PermissionId::new("native-check"),
            tool_call,
            grant: None,
            subagent: Some("build".into()),
            options: vec![
                option("allow", "Allow once", PermissionOptionKind::AllowOnce),
                option("reject", "Reject", PermissionOptionKind::RejectOnce),
            ],
        },
    ]
}

fn failed() -> [ThreadEvent; 5] {
    let mut check = ToolCall::new(
        ToolCallId::new("build-check"),
        "Run the build check",
        ToolKind::Execute,
    );
    check.status = ToolStatus::Failed;
    check.content.push(ToolCallContent::Text {
        text: "Could not find the build configuration.".into(),
    });
    [
        status(
            "tests",
            "Review replay tests",
            SubagentStatus::Completed,
            None,
        ),
        native("build", NativeSubagentItem::ToolCall(check)),
        status(
            "build",
            "Check build settings",
            SubagentStatus::Failed,
            None,
        ),
        message("\n\nThe build check could not find its configuration file."),
        done(),
    ]
}

fn nested() -> [ThreadEvent; 2] {
    [
        status(
            "fixtures",
            "Trace missing rows",
            SubagentStatus::Running,
            Some("tests"),
        ),
        child(
            "fixtures",
            "Comparing the saved sequence with the replay window.",
        ),
    ]
}

fn settled() -> Vec<ThreadEvent> {
    let mut edit = ToolCall::new(
        ToolCallId::new("edit"),
        "Update replay tests",
        ToolKind::Edit,
    );
    edit.status = ToolStatus::Completed;
    edit.locations.push(Location {
        path: "replay_test.rs".into(),
        line: Some(12),
    });
    edit.content.push(ToolCallContent::Diff(Diff {
        operation: None,
        unified_patch: None,
        path: "replay_test.rs".into(),
        old_text: Some("assert_eq!(events.len(), 2);\n".into()),
        new_text: "assert_eq!(events.len(), 2);\nassert_eq!(events[1].seq, Seq(3));\n".into(),
    }));
    vec![
        native(
            "tests",
            NativeSubagentItem::ToolCallUpdate(
                ToolCallUpdate::new(ToolCallId::new("read")).status(ToolStatus::Completed),
            ),
        ),
        native("tests", NativeSubagentItem::ToolCall(edit)),
        child(
            "tests",
            "Added an assertion for the original sequence number.",
        ),
        status(
            "tests",
            "Review replay tests",
            SubagentStatus::Completed,
            None,
        ),
        status(
            "build",
            "Check build settings",
            SubagentStatus::Completed,
            None,
        ),
        done(),
    ]
}

fn native(id: &str, item: NativeSubagentItem) -> ThreadEvent {
    ThreadEvent::NativeSubagentEntry {
        owning_turn_start: None,
        id: id.into(),
        item,
    }
}

fn child(id: &str, text: &str) -> ThreadEvent {
    native(id, NativeSubagentItem::MessageChunk { text: text.into() })
}

fn launch(id: &str, title: &str) -> ThreadEvent {
    ThreadEvent::ToolCall(ToolCall::new(ToolCallId::new(id), title, ToolKind::Other))
}

fn status(id: &str, title: &str, status: SubagentStatus, parent: Option<&str>) -> ThreadEvent {
    ThreadEvent::Subagent {
        id: id.into(),
        title: Some(title.into()),
        status,
        parent: parent.map(str::to_owned),
        tool_call: parent.is_none().then(|| ToolCallId::new(id)),
    }
}

fn prompt(text: &str) -> ThreadEvent {
    ThreadEvent::UserMessage { text: text.into() }
}

fn message(text: &str) -> ThreadEvent {
    ThreadEvent::MessageChunk { text: text.into() }
}

fn done() -> ThreadEvent {
    ThreadEvent::TurnEnd {
        failure: None,
        stop_origin: None,
        reason: StopReason::Completed,
        detail: None,
    }
}

fn option(id: &str, label: &str, kind: PermissionOptionKind) -> PermissionOption {
    PermissionOption {
        id: PermissionOptionId::new(id),
        label: label.into(),
        kind,
    }
}
