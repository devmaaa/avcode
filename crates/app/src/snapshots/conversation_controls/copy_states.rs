//! Presses the real Copy shortcut at each waiting state of a running turn and
//! checks the clipboard says what the conversation says: the opening prompt
//! even when the loaded window starts later, streaming text, a tool with the
//! status its card states, a request and a question as waiting, an open
//! native timeline with its text and marked as still running, and never an
//! ending or a decision that has not happened.

use std::time::Duration;

use avcode_engine::{EngineConfig, Script};
use avcode_events::{
    NativeSubagentItem, PermissionOption, PermissionOptionId, PermissionOptionKind, Question,
    QuestionRequest, SubagentStatus, ThreadEvent, ToolCall, ToolCallContent, ToolCallId, ToolKind,
    ToolStatus,
};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{ClipboardItem, px, size};

use crate::snapshots::{Fixture, Result};
use crate::thread::Item;
use crate::thread_markdown::{NOT_INCLUDED, PERMISSION_WAITING, QUESTION_WAITING, STILL_RUNNING};
use crate::thread_tab::copy_notice::CopyNotice;

/// Words a copy made while the turn runs may never contain.
const UNTRUE: [&str; 4] = [
    "Turn completed",
    "Request cancelled",
    "No decision recorded",
    "Turn ended before",
];

pub(super) fn run() -> Result<()> {
    running_turn()?;
    waiting_question()?;
    missing_row()?;
    log::info!("Copy stated each waiting state as the conversation does");
    Ok(())
}

fn fixture(name: &str, script: Script) -> Result<Fixture> {
    Fixture::with_config(
        EngineConfig::default().script(name, script),
        size(px(1080.), px(760.)),
        ThemeMode::Light,
    )
}

/// Copies the thread through the shortcut and returns the clipboard, which
/// may not state any of [`UNTRUE`].
fn copy(fixture: &mut Fixture, state: &str) -> Result<String> {
    let text = copy_text(fixture)?;
    if let Some(word) = UNTRUE.iter().find(|word| text.contains(*word)) {
        return Err(format!("Copy at {state} said “{word}”:\n{text}").into());
    }
    Ok(text)
}

/// Copies the thread through the shortcut over a sentinel clipboard.
pub(super) fn copy_text(fixture: &mut Fixture) -> Result<String> {
    fixture.cx.update(|cx| {
        crate::clipboard::write(cx, ClipboardItem::new_string("sentinel".into()));
    });
    fixture.window(|window, cx| window.press("cmd-shift-c", cx))?;
    fixture.wait("whole-thread Copy", |view| {
        view.active_tab()
            .is_some_and(|tab| matches!(tab.copy_status, Some(CopyNotice::Copied(_))))
    })?;
    let text = fixture
        .cx
        .update(|cx| cx.read_from_clipboard().and_then(|item| item.text()))
        .ok_or("Copy left no text")?;
    Ok(text)
}

pub(super) fn expect(text: &str, state: &str, words: &[&str]) -> Result<()> {
    match words.iter().find(|word| !text.contains(*word)) {
        Some(word) => Err(format!("Copy at {state} left out “{word}”:\n{text}").into()),
        None => Ok(()),
    }
}

fn script() -> Script {
    let id = ToolCallId::new("copy-tool");
    let mut tool = ToolCall::new(id.clone(), "Prepared tool", ToolKind::Read);
    tool.status = ToolStatus::InProgress;
    tool.content.push(ToolCallContent::Text {
        text: "Output received so far".into(),
    });
    let mut script = Script::new()
        .emit(
            Duration::from_millis(750),
            ThreadEvent::MessageChunk {
                text: "partial reply".into(),
            },
        )
        .emit(Duration::from_millis(750), ThreadEvent::ToolCall(tool))
        .emit(
            Duration::from_millis(750),
            ThreadEvent::Subagent {
                id: "copy-native".into(),
                status: SubagentStatus::Running,
                title: Some("Prepared native".into()),
                parent: None,
                tool_call: None,
            },
        )
        .emit(
            Duration::ZERO,
            ThreadEvent::NativeSubagentEntry {
                id: "copy-native".into(),
                item: NativeSubagentItem::MessageChunk {
                    text: "Native-only reply".into(),
                },
                owning_turn_start: None,
            },
        );
    // Enough entries that the loaded window no longer reaches the opening.
    for index in 0..420 {
        script = script.emit(
            Duration::ZERO,
            ThreadEvent::EngineNotice {
                text: format!("Prepared entry {index}"),
            },
        );
        if index % 25 == 0 {
            script = script.flush_output();
        }
    }
    script.ask_permission(
        Duration::ZERO,
        id,
        vec![PermissionOption {
            id: PermissionOptionId::new("no"),
            label: "Decline".into(),
            kind: PermissionOptionKind::RejectOnce,
        }],
    )
}

fn has_item(fixture: &mut Fixture, test: impl Fn(&Item) -> bool) -> bool {
    fixture.read(|view| {
        view.active_tab()
            .is_some_and(|tab| tab.copy.borrow().items().iter().any(&test))
    })
}

fn running_turn() -> Result<()> {
    let mut fixture = fixture("copy-states", script())?;
    fixture.start("copy-states", None)?;
    fixture.prompt("Opening marker")?;
    fixture.wait("the opening entry", |view| {
        view.active_tab()
            .is_some_and(|tab| tab.copy.borrow().turn_running())
    })?;
    let opening = copy(&mut fixture, "the opening")?;
    expect(&opening, "the opening", &["Opening marker"])?;
    fixture.wait("the stream", |view| {
        view.active_tab().is_some_and(|tab| {
            tab.copy
                .borrow()
                .items()
                .iter()
                .any(|item| matches!(item, Item::Message { text } if text == "partial reply"))
        })
    })?;
    let streaming = copy(&mut fixture, "streaming text")?;
    expect(&streaming, "streaming text", &["partial reply"])?;
    fixture.wait("the running tool", |view| {
        view.active_tab().is_some_and(|tab| {
            tab.copy.borrow().items().iter().any(
                |item| matches!(item, Item::Tool(call) if call.status == ToolStatus::InProgress),
            )
        })
    })?;
    let tool = copy(&mut fixture, "a running tool")?;
    expect(
        &tool,
        "a running tool",
        &["Prepared tool\n\nRunning\n", "Output received so far"],
    )?;
    fixture.wait("the waiting permission past the loaded window", |view| {
        view.active_tab().is_some_and(|tab| {
            tab.copy.borrow().pending_count() == 1 && tab.history.unsearched().is_some()
        })
    })?;
    if has_item(
        &mut fixture,
        |item| matches!(item, Item::User { text } if text == "Opening marker"),
    ) {
        return Err("the loaded window still reached the opening".into());
    }
    let waiting = copy(&mut fixture, "a waiting permission")?;
    expect(
        &waiting,
        "a waiting permission",
        &[
            "Opening marker",
            PERMISSION_WAITING,
            "Prepared native · Working",
            "Native-only reply",
            STILL_RUNNING,
        ],
    )?;
    if waiting.contains(NOT_INCLUDED) {
        return Err(format!("Copy left out a timeline it read:\n{waiting}").into());
    }
    Ok(())
}

fn waiting_question() -> Result<()> {
    let question = "What should the prepared project be named?";
    let script = Script::new().ask_question(
        Duration::from_millis(100),
        QuestionRequest {
            questions: vec![Question {
                key: "name".into(),
                text: question.into(),
                free_text: true,
                required: true,
                ..Default::default()
            }],
            ..Default::default()
        },
    );
    let mut fixture = fixture("copy-question", script)?;
    fixture.start("copy-question", None)?;
    fixture.prompt("Question opener")?;
    fixture.wait("the waiting question", |view| {
        view.active_tab()
            .is_some_and(|tab| tab.copy.borrow().pending_decision_count() == 1)
    })?;
    fixture.frame()?;
    if !fixture.window(|window, _| window.try_find("question-decline").is_some())? {
        return Err("the view did not show the waiting question".into());
    }
    let text = copy(&mut fixture, "a waiting question")?;
    expect(
        &text,
        "a waiting question",
        &["Question opener", question, QUESTION_WAITING],
    )
}

/// Copy read from a SQLite store with one row missing: the pages carry the
/// missing range, Copy says that part could not be read, keeps what is
/// around it, and the turn still open after the newest page stays open.
fn missing_row() -> Result<()> {
    let data = avcode_engine::stress_data::Data::new()?;
    let mut script = Script::new();
    for index in 0..10 {
        script = script.emit(
            Duration::ZERO,
            ThreadEvent::EngineNotice {
                text: format!("Saved entry {index}."),
            },
        );
    }
    let script = script.ask_permission(
        Duration::ZERO,
        ToolCallId::new("missing-tool"),
        vec![PermissionOption {
            id: PermissionOptionId::new("no"),
            label: "Decline".into(),
            kind: PermissionOptionKind::RejectOnce,
        }],
    );
    let mut fixture = Fixture::with_config(
        EngineConfig::default()
            .database_path(data.path())
            .script("copy-missing", script),
        size(px(1080.), px(760.)),
        ThemeMode::Light,
    )?;
    let thread = fixture.start("copy-missing", None)?;
    fixture.prompt("Opening marker")?;
    fixture.wait("the waiting permission", |view| {
        view.active_tab()
            .is_some_and(|tab| tab.copy.borrow().pending_count() == 1)
    })?;
    let removed = rusqlite::Connection::open(data.path())?.execute(
        "DELETE FROM thread_log WHERE thread_id = ?1 AND event_json LIKE ?2",
        rusqlite::params![thread.as_str(), "%Saved entry 4.%"],
    )?;
    if removed != 1 {
        return Err(format!("expected to remove one saved row, removed {removed}").into());
    }
    let text = copy(&mut fixture, "a missing saved row")?;
    expect(
        &text,
        "a missing saved row",
        &[
            "Opening marker",
            "Saved entry 3.",
            crate::thread::replay::HistoryNotice::Unreadable
                .text()
                .as_str(),
            "Saved entry 5.",
            PERMISSION_WAITING,
        ],
    )?;
    if text.contains("Saved entry 4.") {
        return Err(format!("Copy showed the removed row:\n{text}").into());
    }
    Ok(())
}
