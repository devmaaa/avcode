//! Presses the real Copy shortcut on what a person decides on: an
//! asynchronous question that is still waiting after its turn ended, then
//! the same question answered, and a permission whose typed target differs
//! from its tool's title. The clipboard must name the question's state from
//! its own resolution, its options and their descriptions, and the
//! permission's target and offered choices.

use std::time::Duration;

use avcode_engine::{EngineConfig, PermissionDetails, Script};
use avcode_events::{
    EngineEvent, PermissionOption, PermissionOptionId, PermissionOptionKind, PermissionTarget,
    Question, QuestionId, QuestionOption, QuestionOutcome, QuestionRequest, QuestionResponse,
    ThreadEvent, ThreadId, ThreadLogEntry, ToolCall, ToolCallId, ToolKind,
};
use gpui_kit::component::ThemeMode;
use gpui_kit::{px, size};

use super::copy_states::{copy_text, expect};
use crate::snapshots::{Fixture, Result};
use crate::thread_markdown::{PERMISSION_WAITING, QUESTION_WAITING, code_values};

/// A label, an answer and a command whose own characters (the separator,
/// backticks, a heading mark, emphasis, a line break, an invisible
/// character) would change how plain Markdown reads them.
const TRICKY_LABEL: &str = "# a · `b`\nc\u{200b}";
const TRICKY_TYPED: &str = "**typed** · ``t``";
const TRICKY_COMMAND: &str = "rm -rf `prepared` · # build\u{200b}";

/// Each value must come back from a Markdown parse of the copy as exactly
/// one code value, spelled as the review spells it.
fn whole(text: &str, state: &str, values: &[&str]) -> Result<()> {
    let found = code_values(text);
    for value in values {
        let shown = crate::permission::value::ValueLine::of(value)
            .text()
            .to_owned();
        if !found.contains(&shown) {
            return Err(format!("Copy at {state} split or changed {value:?}:\n{text}").into());
        }
    }
    Ok(())
}

pub(super) fn run() -> Result<()> {
    asynchronous_question()?;
    typed_target()?;
    log::info!("Copy named an open question, its choices and a permission's target");
    Ok(())
}

fn fixture(data: &avcode_engine::stress_data::Data, name: &str, script: Script) -> Result<Fixture> {
    Fixture::with_config(
        EngineConfig::default()
            .database_path(data.path())
            .script(name, script),
        size(px(1080.), px(760.)),
        ThemeMode::Light,
    )
}

/// Saves `event` after the thread's last entry, as the engine would, and
/// hands the same entry to the window. A scripted driver may not write a
/// question (the engine reserves those events), and only Codex asks
/// asynchronous ones, so the entry is written to the store directly.
fn save(
    fixture: &mut Fixture,
    data: &avcode_engine::stress_data::Data,
    thread: &ThreadId,
    event: ThreadEvent,
) -> Result<()> {
    let store = rusqlite::Connection::open(data.path())?;
    let saved = || -> Result<avcode_events::Seq> {
        let last: i64 = store.query_row(
            "SELECT MAX(seq) FROM thread_log WHERE thread_id = ?1",
            [thread.as_str()],
            |row| row.get(0),
        )?;
        Ok(avcode_events::Seq(u64::try_from(last)?))
    };
    // The engine may still be saving after the turn ended: write only once
    // the store's last entry stays the same and the window holds it.
    let mut last = saved()?;
    loop {
        fixture.wait("the window to hold the saved entries", |view| {
            view.active_tab()
                .is_some_and(|tab| tab.copy.borrow().last_seq() >= Some(last))
        })?;
        std::thread::sleep(Duration::from_millis(100));
        fixture.frame()?;
        let now = saved()?;
        if now == last {
            break;
        }
        last = now;
    }
    let seq = last.next();
    store.execute(
        "INSERT INTO thread_log (thread_id, seq, time_ms, event_json) VALUES (?1, ?2, ?3, ?4)",
        rusqlite::params![
            thread.as_str(),
            seq.0 as i64,
            0_i64,
            serde_json::to_string(&event)?
        ],
    )?;
    let entry = ThreadLogEntry {
        seq,
        time_ms: 0,
        event,
    };
    fixture.update(|view, window, cx| {
        view.snapshot_engine_event(
            EngineEvent::Thread {
                thread: thread.clone(),
                entry,
            },
            window,
            cx,
        );
    })
}

/// The asynchronous question: a title, a header and options, one with a
/// description and one with tricky characters.
fn request() -> QuestionRequest {
    QuestionRequest {
        title: Some("Prepared setup".into()),
        questions: vec![Question {
            key: "where".into(),
            header: Some("Folder".into()),
            text: "Which folder?".into(),
            options: vec![
                QuestionOption {
                    label: "Local folder".into(),
                    description: Some("Prepared local explanation".into()),
                },
                QuestionOption {
                    label: "Other folder".into(),
                    description: None,
                },
                QuestionOption {
                    label: TRICKY_LABEL.into(),
                    description: None,
                },
            ],
            multi_select: true,
            free_text: true,
            ..Default::default()
        }],
        ..Default::default()
    }
}

fn asynchronous_question() -> Result<()> {
    let data = avcode_engine::stress_data::Data::new()?;
    let mut fixture = fixture(&data, "copy-async", Script::new())?;
    let thread = fixture.start("copy-async", None)?;
    fixture.prompt("Async opener")?;
    fixture.wait("the turn to end", |view| {
        view.active_tab().is_some_and(|tab| {
            let copy = tab.copy.borrow();
            !copy.turn_running() && copy.last_seq().is_some()
        })
    })?;
    let id = QuestionId("async-q-prepared".into());
    save(
        &mut fixture,
        &data,
        &thread,
        ThreadEvent::QuestionRequested {
            id: id.clone(),
            question: request(),
        },
    )?;
    fixture.wait("the waiting question", |view| {
        view.active_tab().is_some_and(|tab| {
            let copy = tab.copy.borrow();
            !copy.turn_running() && copy.pending_decision_count() == 1
        })
    })?;
    let waiting = copy_text(&mut fixture)?;
    expect(
        &waiting,
        "an open question after its turn",
        &[
            "Async opener",
            QUESTION_WAITING,
            "Prepared setup",
            "Which folder?",
            "`Local folder`: Prepared local explanation",
            "Other folder",
        ],
    )?;
    if waiting.contains("Turn ended before an answer") {
        return Err(format!("Copy closed a question still waiting:\n{waiting}").into());
    }
    save(
        &mut fixture,
        &data,
        &thread,
        ThreadEvent::QuestionResolved {
            id,
            outcome: QuestionOutcome::Answered {
                answers: vec![QuestionResponse {
                    key: "where".into(),
                    selected: vec!["Local folder".into(), TRICKY_LABEL.into()],
                    text: Some(TRICKY_TYPED.into()),
                }],
            },
        },
    )?;
    fixture.wait("the answered question", |view| {
        view.active_tab()
            .is_some_and(|tab| tab.copy.borrow().pending_decision_count() == 0)
    })?;
    let answered = copy_text(&mut fixture)?;
    expect(
        &answered,
        "the answered question",
        &["Answered", "Which folder?", "- Chosen: `Local folder`"],
    )?;
    whole(
        &answered,
        "the answered question",
        &["Local folder", TRICKY_LABEL, TRICKY_TYPED],
    )?;
    if answered.contains(QUESTION_WAITING) {
        return Err(format!("Copy still called the question waiting:\n{answered}").into());
    }
    Ok(())
}

fn typed_target() -> Result<()> {
    let data = avcode_engine::stress_data::Data::new()?;
    let id = ToolCallId::new("copy-target");
    let script = Script::new()
        .emit(
            Duration::ZERO,
            ThreadEvent::ToolCall(ToolCall::new(
                id.clone(),
                "Prepared cleanup",
                ToolKind::Execute,
            )),
        )
        .ask_permission_with_details(
            Duration::ZERO,
            id,
            vec![
                PermissionOption {
                    id: PermissionOptionId::new("run"),
                    label: "Run".into(),
                    kind: PermissionOptionKind::AllowOnce,
                },
                PermissionOption {
                    id: PermissionOptionId::new("no"),
                    label: "Decline".into(),
                    kind: PermissionOptionKind::RejectOnce,
                },
            ],
            PermissionDetails {
                kind: ToolKind::Execute,
                target: Some(PermissionTarget::CommandLine {
                    command: TRICKY_COMMAND.into(),
                }),
                ..PermissionDetails::default()
            },
        );
    let mut fixture = fixture(&data, "copy-target", script)?;
    fixture.start("copy-target", None)?;
    fixture.prompt("Target opener")?;
    fixture.wait("the waiting permission", |view| {
        view.active_tab()
            .is_some_and(|tab| tab.copy.borrow().pending_count() == 1)
    })?;
    let text = copy_text(&mut fixture)?;
    expect(
        &text,
        "a permission with a typed target",
        &[
            "Prepared cleanup",
            "Choices offered:\n\n- `Allow once`\n- `Deny once`",
            PERMISSION_WAITING,
        ],
    )?;
    whole(
        &text,
        "a permission with a typed target",
        &[TRICKY_COMMAND, "Allow once", "Deny once"],
    )
}
