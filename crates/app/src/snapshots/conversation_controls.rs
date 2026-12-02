//! Off-screen keyboard exercise for the composer and thread.

use avcode_events::{EngineEvent, Seq, StopReason, ThreadEvent, ThreadId, ThreadLogEntry};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{EntityInputHandler as _, px, size};

use super::{Fixture, Result, scenes};

mod busy;
mod copy_decisions;
mod copy_states;
mod edge;
mod find_parity;
mod long;
mod paste;
mod retry;
mod window_limits;

pub(super) fn run() -> Result<()> {
    sending_a_recalled_prompt_keeps_the_draft()?;
    recall_and_search()?;
    permission_and_stop()?;
    busy::return_while_running()?;
    busy::stalled()?;
    busy::usage_reset_redraws()?;
    paste::image_and_files()?;
    long::parts()?;
    edge::composition_and_limit()?;
    edge::paste_grow_and_undo()?;
    edge::markdown_parity()?;
    find_parity::shown_text_is_drawn_text()?;
    window_limits::run()?;
    copy_states::run()?;
    copy_decisions::run()?;
    edge::distinct_code_copy()?;
    retry::keeps_an_identical_draft()?;
    disclosure_anchor()?;
    log::info!(
        "conversation checks passed: recall, search, permission, Stop, and disclosure anchor"
    );
    Ok(())
}

fn recall_and_search() -> Result<()> {
    let mut fixture = Fixture::new(
        "long-thread",
        0.,
        size(px(670.), px(440.)),
        ThemeMode::Light,
    )?;
    scenes::history(&mut fixture)?;
    fixture.window(|window, cx| {
        window.input("Unsent thought", cx);
        window.press("cmd-left", cx);
        window.press("up", cx);
    })?;
    expect_editor(&mut fixture, "Check log entry **500**.")?;
    wait_draft(&mut fixture, "Unsent thought")?;
    fixture.window(|window, cx| window.press("up", cx))?;
    expect_editor(&mut fixture, "Check log entry **499**.")?;
    fixture.window(|window, cx| {
        window.press("down", cx);
        window.press("down", cx);
    })?;
    expect_editor(&mut fixture, "Unsent thought")?;
    fixture.window(|window, cx| {
        window.press("cmd-left", cx);
        window.press("up", cx);
        window.press("escape", cx);
    })?;
    expect_editor(&mut fixture, "Unsent thought")?;
    log::info!("Prompt recall navigation keeps the edited draft");
    find(&mut fixture)?;
    fixture.window(|window, cx| window.press("escape", cx))?;
    let (first, next) = fixture
        .read(|view| {
            let tab = view.active_tab()?;
            Some((tab.info.id.clone(), tab.copy.borrow().last_seq()?.next()))
        })
        .ok_or("no thread")?;
    let second = fixture.start("markdown-tour", None)?;
    draft(&mut fixture)?;
    inactive_stream(&mut fixture, &first, next)?;
    if !fixture.read(|view| {
        view.active_tab()
            .is_some_and(|tab| tab.info.id == second && tab.draft.starts_with("What happens if"))
    }) {
        return Err("A background turn changed the active thread or draft".into());
    }
    fixture.open(&first)?;
    wait_draft(&mut fixture, "Unsent thought")?;
    fixture.open(&second)?;
    wait_draft(
        &mut fixture,
        "What happens if the next recorded entry is missing?",
    )
}

fn sending_a_recalled_prompt_keeps_the_draft() -> Result<()> {
    let mut fixture = Fixture::with_config(
        avcode_engine::EngineConfig::default().script_delay_factor(0.0),
        size(px(670.), px(440.)),
        ThemeMode::Light,
    )?;
    fixture.window(|window, cx| window.press("cmd-n", cx))?;
    fixture.frame()?;
    fixture.prompt("An earlier message")?;
    fixture.wait("the earlier turn to end", |view| {
        scenes::ended(view) && view.active_tab().is_some_and(|tab| !tab.sending())
    })?;
    fixture.window(|window, cx| {
        window.input("Keep this draft", cx);
        window.press("cmd-left", cx);
        window.press("up", cx);
    })?;
    expect_editor(&mut fixture, "An earlier message")?;
    wait_draft(&mut fixture, "Keep this draft")?;
    fixture.window(|window, cx| window.press("enter", cx))?;
    fixture.wait("the recalled send receipt", |view| {
        view.active_tab()
            .is_some_and(|tab| !tab.sending() && tab.recall.preview().is_none())
    })?;
    expect_editor(&mut fixture, "Keep this draft")?;
    wait_draft(&mut fixture, "Keep this draft")?;
    fixture.window(|window, cx| {
        window.press("cmd-left", cx);
        window.press("up", cx);
        window.press("cmd-right", cx);
        window.input(" with an edit", cx);
    })?;
    wait_draft(&mut fixture, "An earlier message with an edit")?;
    log::info!(
        "A recalled prompt preserves the draft through send and becomes the draft when edited"
    );
    Ok(())
}

fn inactive_stream(fixture: &mut Fixture, thread: &ThreadId, seq: Seq) -> Result<()> {
    let events = [
        ThreadEvent::UserMessage {
            text: "A background turn".into(),
        },
        ThreadEvent::MessageChunk {
            text: "Only this thread receives the answer.".into(),
        },
        ThreadEvent::TurnEnd {
            failure: None,
            stop_origin: None,
            reason: StopReason::Completed,
            detail: None,
        },
    ];
    fixture.update(|view, window, cx| {
        let entries = events.into_iter().scan(seq, |seq, event| {
            let entry = ThreadLogEntry {
                seq: *seq,
                time_ms: 0,
                event,
            };
            *seq = seq.next();
            Some(EngineEvent::Thread {
                thread: thread.clone(),
                entry,
            })
        });
        view.apply_batch(entries.collect(), window, cx);
    })
}

pub(super) fn find(fixture: &mut Fixture) -> Result<()> {
    let (count, previous) = fixture
        .read(|view| {
            let tab = view.active_tab()?;
            let shown = tab.conversation_copy();
            let copy = shown.borrow();
            let prompts = copy.timeline.prompts();
            Some((prompts.len(), *prompts.iter().rev().nth(1)?))
        })
        .ok_or("the reading window has fewer than two prompts to find")?;
    let expected = format!("{count} of {count}");
    fixture.window(|window, cx| window.press("cmd-f", cx))?;
    fixture.frame()?;
    fixture.window(|window, cx| window.input("log entry", cx))?;
    fixture.wait("find results", |view| {
        view.active_tab()
            .is_some_and(|tab| tab.conversation.search.count() == expected)
    })?;
    fixture.window(|window, cx| window.press("shift-enter", cx))?;
    fixture.wait("previous find result", |view| {
        view.active_tab()
            .is_some_and(|tab| tab.conversation.search.current_item() == Some(previous))
    })
}

fn permission_and_stop() -> Result<()> {
    let mut fixture = Fixture::new("permission", 0., size(px(670.), px(440.)), ThemeMode::Dark)?;
    fixture.prompt("Write the report")?;
    pending(&mut fixture)?;
    fixture.permission_ready()?;
    fixture.window(|window, cx| {
        window.press("cmd-shift-a", cx);
        window.press("cmd-1", cx);
    })?;
    fixture.wait("keyboard permission answer", scenes::ended)?;
    fixture.prompt("Review a different report")?;
    pending(&mut fixture)?;
    fixture.window(|window, cx| window.press("cmd-f", cx))?;
    fixture.frame()?;
    fixture.window(|window, cx| window.press("escape", cx))?;
    if fixture.read(|view| {
        view.active_tab()
            .is_some_and(|tab| tab.conversation.search.open || tab.stopping())
    }) {
        return Err("Escape in the search bar did not dismiss search by itself".into());
    }
    let input = fixture.read(|view| view.snapshot_composer());
    fixture.window(|window, cx| {
        input.update(cx, |input, cx| {
            input.replace_and_mark_text_in_range(None, "に", Some(1..1), window, cx);
        });
        window.press("escape", cx);
    })?;
    if fixture.read(|view| view.active_tab().is_some_and(|tab| tab.stopping())) {
        return Err("Escape during composition stopped the turn".into());
    }
    fixture.window(|window, cx| {
        input.update(cx, |input, cx| {
            input.replace_text_in_range(None, "", window, cx);
        });
    })?;
    fixture.click("stop")?;
    if !fixture.read(|view| view.active_tab().is_some_and(|tab| tab.stopping())) {
        return Err("Stop did not show its pending state before the next frame".into());
    }
    fixture.wait("Stop confirmation", |view| {
        scenes::ended(view)
            && view
                .active_tab()
                .is_some_and(|tab| !tab.stopping() && tab.copy.borrow().pending_count() == 0)
    })
}

fn disclosure_anchor() -> Result<()> {
    let mut fixture = Fixture::new("tool-calls", 0., size(px(670.), px(440.)), ThemeMode::Light)?;
    for turn in 1..=5 {
        fixture.prompt("Review the checks")?;
        fixture.wait("tool turn to settle", |view| {
            scenes::ended(view)
                && view
                    .active_tab()
                    .is_some_and(|tab| tab.copy.borrow().timeline.prompts().len() == turn)
        })?;
    }
    let (id, list, third_turn) = fixture
        .read(|view| {
            let tab = view.active_tab()?;
            let copy = tab.copy.borrow();
            Some((
                tab.info.id.clone(),
                tab.list.clone(),
                *copy.timeline.prompts().get(2)?,
            ))
        })
        .ok_or("no tool turns")?;
    scenes::scroll_to(&mut fixture, third_turn)?;
    let anchor = list.logical_scroll_top();
    for _ in 0..2 {
        fixture.update(|view, _, cx| view.toggle_activity(&id, 1, cx))?;
        fixture.frame()?;
        if list.logical_scroll_top() != anchor {
            return Err("disclosing earlier work changed the reading position".into());
        }
    }
    Ok(())
}

fn pending(fixture: &mut Fixture) -> Result<()> {
    fixture.wait("pending permission", |view| {
        view.active_tab()
            .is_some_and(|tab| tab.copy.borrow().pending_count() > 0)
    })
}

fn expect_editor(fixture: &mut Fixture, wanted: &str) -> Result<()> {
    fixture.frame()?;
    let value = fixture.update(|view, _, cx| view.snapshot_editor_value(cx))?;
    if value.as_ref() != wanted {
        return Err(format!("expected {wanted:?} in the editor, saw {value:?}").into());
    }
    Ok(())
}

fn wait_draft(fixture: &mut Fixture, wanted: &str) -> Result<()> {
    fixture.wait(wanted, |view| {
        view.active_tab()
            .is_some_and(|tab| tab.draft.as_ref() == wanted)
    })
}

pub(super) fn draft(fixture: &mut Fixture) -> Result<()> {
    fixture.window(|window, cx| {
        window.input("What happens if the next recorded entry is missing?", cx);
    })?;
    wait_draft(
        fixture,
        "What happens if the next recorded entry is missing?",
    )
}

pub(super) fn detached(fixture: &mut Fixture) -> Result<()> {
    fixture.wait("a partial answer to fill the viewport", |view| {
        scenes::answer_len(view) > 2_000
    })?;
    scenes::scroll_to(fixture, 0)?;
    fixture.wait("a reply while reading away from the tail", |view| {
        view.active_tab()
            .is_some_and(|tab| tab.conversation.new_reply.get())
    })
}

pub(super) fn multiple(fixture: &mut Fixture) -> Result<()> {
    use avcode_events::{
        Location, PermissionId, PermissionOption, PermissionOptionId, PermissionOptionKind,
        ThreadEvent, ToolCall, ToolCallId, ToolKind,
    };

    fixture.prompt("Review the report and the replay checks.")?;
    pending(fixture)?;
    let tool = ToolCallId::new("review-fixture");
    super::thread_setup::timeline::apply(
        fixture,
        vec![
            ThreadEvent::ToolCall(ToolCall {
                locations: vec![Location {
                    path: "tests/fixtures/replay.jsonl".into(),
                    line: Some(11),
                }],
                ..ToolCall::new(tool.clone(), "Review the replay fixture", ToolKind::Read)
            }),
            ThreadEvent::PermissionRequest {
                target: None,
                id: PermissionId::new("review-fixture"),
                tool_call: tool,
                options: vec![PermissionOption {
                    id: PermissionOptionId::new("preview-allow"),
                    label: "Allow".into(),
                    kind: PermissionOptionKind::AllowOnce,
                }],
                grant: None,
                subagent: None,
            },
        ],
    )?;
    fixture.wait("second permission request", |view| {
        view.active_tab()
            .is_some_and(|tab| tab.copy.borrow().pending_count() == 2)
    })?;
    fixture.click("permission-next")
}

pub(super) fn stopping(fixture: &mut Fixture) -> Result<()> {
    // Keep the saved end queued while capturing the immediate local response.
    fixture.window(|window, cx| window.press("cmd-.", cx))?;
    fixture.window(|window, cx| {
        window.simulate_next_frame(cx);
        window.draw(cx).clear(cx);
    })
}
