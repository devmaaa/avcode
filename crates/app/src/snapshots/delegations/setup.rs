use std::time::Duration;

use avcode_engine::{
    EngineConfig, PermissionDetails, Script, ScriptDelegation, ScriptDelegationMatch, ScriptTool,
};
use avcode_events::{
    Delegate, DelegationCall, Harness, PermissionMode, PermissionOption, PermissionOptionId,
    PermissionOptionKind, ThreadEvent, ToolCall, ToolCallId, ToolKind,
};
use gpui_kit::component::ThemeMode;
use gpui_kit::{Pixels, Size};

use crate::snapshots::{Fixture, Result};
use crate::thread::{Item, delegation::CardState};

const SCRIPT: &str = "prepared-delegation";
const TITLE: &str = "Review storage recovery";
const ASSIGNMENT: &str = "Check that interrupted work leaves the thread log readable.";
const LONG_ASSIGNMENT: &str = "Review the replay after a failed append. Check which records are durable, where the latest successful sequence is stored, and how a recovered child rejoins its parent. Then outline the smallest regression test that would cover a failed SQLite transaction.";

pub(super) fn fixture(scene: &str, dimensions: Size<Pixels>, mode: ThemeMode) -> Result<Fixture> {
    start(config(scene), dimensions, mode)
}

pub(super) fn start(
    config: EngineConfig,
    dimensions: Size<Pixels>,
    mode: ThemeMode,
) -> Result<Fixture> {
    let mut fixture = Fixture::with_config(config, dimensions, mode)?;
    fixture.start(SCRIPT, None)?;
    fixture.wait("the parent log", |view| {
        view.active_tab().is_some_and(|tab| tab.ready())
    })?;
    Ok(fixture)
}

pub(super) fn config(scene: &str) -> EngineConfig {
    EngineConfig::default()
        .script_delay_factor(0.)
        .script(SCRIPT, parent(scene))
        .delegation_script(Harness::Codex, "prepared-review", child())
        .delegation_script(Harness::Antigravity, "prepared-wait", ordering_child(scene))
        .delegation_script(
            Harness::ClaudeCode,
            "prepared-tests",
            Script::new()
                .emit(
                    Duration::ZERO,
                    message("The test suite stopped before it could open the recording."),
                )
                .fail("Could not open the prepared recording."),
        )
}

fn ordering_child(scene: &str) -> Script {
    if scene == "delegation-parent-waiting" {
        return Script::new().delegation(ScriptDelegation::Hold);
    }
    Script::new().emit(
        Duration::ZERO,
        message("The sequence number survives reopening the thread."),
    )
}

fn parent(scene: &str) -> Script {
    let opening = if scene == "delegation-child-failed" {
        "I’ll delegate the recorded-session checks."
    } else {
        "I’ll delegate the storage review."
    };
    let script = Script::new().emit(Duration::ZERO, message(opening));
    let (title, assignment) = if scene == "delegation-ask-long" {
        (
            "Review replay and recovery after an interrupted delegated assignment",
            LONG_ASSIGNMENT,
        )
    } else {
        (TITLE, ASSIGNMENT)
    };
    if scene == "delegation-child-failed" {
        return launch(
            script,
            "tests",
            "Check the recorded-session tests",
            ASSIGNMENT,
            Harness::ClaudeCode,
        )
        .on_wake(Script::new());
    }
    let mut script = launch(script, "storage", title, assignment, Harness::Codex);
    if scene == "delegation-parent-waiting" {
        script = launch(
            script,
            "order",
            "Verify replay order",
            ASSIGNMENT,
            Harness::Antigravity,
        );
    }
    if matches!(scene, "delegation-cohort" | "delegation-thread-tree") {
        script = launch(
            script,
            "tests",
            "Check the recorded-session tests",
            ASSIGNMENT,
            Harness::ClaudeCode,
        );
        script = launch(
            script,
            "order",
            "Verify replay order",
            ASSIGNMENT,
            Harness::Antigravity,
        );
    }
    let history = Script::new().emit(
        Duration::ZERO,
        message("The replay review covered the ordered thread log, overlapping saved pages, and the permission requests restored from the latest entry."),
    );
    let result = match scene {
        "delegation-child-cancelled" => "The storage review was cancelled.",
        "delegation-recovered-results" => {
            "The storage review was interrupted. Its partial results are recorded."
        }
        _ => {
            "The storage review is complete. The recovery test should cover a failed append before reopening."
        }
    };
    script
        .on_person_prompt("What did the earlier replay review cover?", history)
        .on_wake(Script::new().emit(Duration::ZERO, message(result)))
}

fn launch(script: Script, id: &str, title: &str, task: &str, harness: Harness) -> Script {
    script
        .delegation(ScriptDelegation::Submit {
            bind: id.into(),
            tool: ScriptTool::Call(DelegationCall::Delegate(Delegate {
                client_request_id: id.into(),
                task: task.into(),
                title: Some(title.into()),
                harness: Some(harness),
                model: None,
                permission_mode: None,
            })),
        })
        .delegation(ScriptDelegation::Branch {
            bind: id.into(),
            outcome: ScriptDelegationMatch::Success,
            matched: Vec::new(),
            otherwise: Vec::new(),
        })
}

fn child() -> Script {
    let tool = ToolCallId::new("read-recovery-log");
    let options = [
        ("allow", "Allow once", PermissionOptionKind::AllowOnce),
        ("reject", "Reject", PermissionOptionKind::RejectOnce),
    ]
    .map(|(id, label, kind)| PermissionOption {
        id: PermissionOptionId::new(id),
        label: label.into(),
        kind,
    });
    Script::new()
        .emit(Duration::ZERO, message("I’ll compare the saved sequences with the replay order."))
        .emit(Duration::ZERO, ThreadEvent::ToolCall(ToolCall::new(
            tool.clone(), "Read the recovery log", ToolKind::Read,
        )))
        .ask_permission_with_details(
            Duration::ZERO,
            tool,
            options.into(),
            PermissionDetails {
                kind: ToolKind::Read,
                target: Some(avcode_events::PermissionTarget::Path {
                    path: "crates/storage/src/thread_log.rs".into(),
                }),
                ..Default::default()
            },
        )
        .emit(Duration::ZERO, message("The log remains readable after an interrupted append. A replay regression test should stop after recording the first entry, reopen the thread, and confirm the sequence is still contiguous."))
}

pub(super) fn message(text: &str) -> ThreadEvent {
    ThreadEvent::MessageChunk { text: text.into() }
}

pub(super) fn set_mode(fixture: &mut Fixture, mode: PermissionMode) -> Result<()> {
    fixture.update(|view, _, cx| view.snapshot_delegation_mode(mode, cx))?;
    fixture.wait("the mode to change", |view| {
        view.active_tab()
            .is_some_and(|tab| tab.copy.borrow().mode().effective == mode)
    })
}

pub(super) fn prompt(fixture: &mut Fixture) -> Result<()> {
    fixture.prompt("Check how delegated threads recover after an interrupted append.")
}

pub(super) fn wait_for_permission(fixture: &mut Fixture) -> Result<()> {
    fixture.wait("the launch permission", |view| {
        view.active_tab()
            .is_some_and(|tab| tab.copy.borrow().pending_count() > 0)
    })
}

pub(super) fn allow_all(fixture: &mut Fixture) -> Result<()> {
    wait_for_permission(fixture)?;
    fixture.permission_ready()?;
    fixture.click("permission-always")
}

pub(super) fn wait_for_state(fixture: &mut Fixture, key: &str, desired: CardState) -> Result<()> {
    fixture.wait("the delegation state", |view| {
        let Some(tab) = view.active_tab() else {
            return false;
        };
        tab.copy.borrow().delegations.ordered().any(|(_, card)| {
            if card
                .request
                .as_ref()
                .is_none_or(|request| request.client_request_id != key)
            {
                return false;
            }
            let child = card
                .link
                .as_ref()
                .and_then(|link| view.delegation_summary(&link.child));
            card.card_state(child) == desired
        })
    })
}

pub(super) fn waiting(fixture: &mut Fixture, key: &str) -> Result<()> {
    wait_for_state(fixture, key, CardState::Waiting)?;
    fixture.wait("the parent to wait for its child", |view| {
        view.active_tab().is_some_and(|tab| {
            !tab.running()
                && view
                    .delegation_summary(&tab.info.id)
                    .is_some_and(|summary| {
                        summary.activity == avcode_events::ThreadActivity::WaitingForChildren
                    })
        })
    })
}

pub(super) fn item(fixture: &mut Fixture, key: &str) -> Result<usize> {
    fixture
        .read(|view| {
            view.active_tab()?
                .copy
                .borrow()
                .delegations
                .ordered()
                .find_map(|(_, card)| {
                    (card.request.as_ref()?.client_request_id == key)
                        .then_some(card.item)
                        .flatten()
                })
        })
        .ok_or_else(|| format!("no card for {key}").into())
}

pub(super) fn open_child(fixture: &mut Fixture, key: &str) -> Result<()> {
    let item = item(fixture, key)?;
    focus_card(fixture, item)?;
    fixture.click(("open-delegation", item))?;
    fixture.wait("the child with a composer", |view| {
        view.active_tab().is_some_and(|tab| {
            tab.ready() && tab.copy.borrow().delegations.assignment_parent.is_some()
        })
    })
}

pub(super) fn open_activity(fixture: &mut Fixture, item: usize) -> Result<()> {
    focus_card(fixture, item)?;
    let (group, open) = fixture
        .read(|view| {
            let tab = view.active_tab()?;
            let copy = tab.copy.borrow();
            let &group = copy.timeline.rows().get(copy.timeline.row(item)?)?;
            Some((
                group,
                tab.conversation.expanded_activity.borrow().contains(&group),
            ))
        })
        .ok_or("missing delegation group")?;
    if !open {
        fixture.click(("disclose-activity", group))?;
    }
    Ok(())
}

fn focus_card(fixture: &mut Fixture, item: usize) -> Result<()> {
    fixture.update(|view, _, cx| {
        if let Some(tab) = view.active_tab() {
            let id = tab.info.id.clone();
            view.reveal_conversation_item(&id, item, false, cx);
        }
    })?;
    fixture.frame()?;
    Ok(())
}

pub(super) fn wait_for_delivery(fixture: &mut Fixture) -> Result<()> {
    fixture.wait("settled results ready for delivery", |view| {
        view.active_tab().is_some_and(|tab| {
            view.delegation_summary(&tab.info.id)
                .is_some_and(|summary| {
                    tab.copy
                        .borrow()
                        .delegations
                        .ready_to_deliver(summary, tab.can_stop())
                })
        })
    })
}

pub(super) fn wait_for_wake(fixture: &mut Fixture) -> Result<()> {
    fixture.wait("the engine results row", |view| {
        view.active_tab().is_some_and(|tab| {
            tab.copy.borrow().items().iter().any(|item| {
                matches!(
                    item,
                    Item::Engine {
                        source: avcode_events::EngineMessageSource::DelegationResults { .. },
                        ..
                    }
                )
            })
        })
    })
}

pub(super) fn verify_tree(fixture: &mut Fixture) -> Result<()> {
    fixture.wait("the three child rows", |view| {
        let Some(parent) = view.active_tab().map(|tab| &tab.info.id) else {
            return false;
        };
        view.thread_rows().is_some_and(|rows| {
            rows.iter()
                .filter(|row| row.summary.info.parent.as_ref() == Some(parent) && row.depth > 0)
                .count()
                == 3
        })
    })
}
