//! Off-screen checks for shell states with a scripted engine.

use std::{cell::Cell, rc::Rc, time::Duration};

use avcode_engine::EngineConfig;
use avcode_events::{
    DriverSpec, EngineEvent, Seq, ThreadEvent, ThreadId, ThreadInfo, ThreadLogEntry, ThreadSummary,
};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{base, size};

use super::{Fixture, Result, id, make_summary, press};
use crate::{theme, thread::Item};

const BASE_TIME: u64 = 1_700_000_000_000;

pub(super) fn workspace() -> Result<Fixture> {
    Fixture::with_config(
        EngineConfig::default().script_delay_factor(0.0),
        size(theme::MIN_WIDTH, theme::MIN_HEIGHT),
        ThemeMode::Dark,
    )
}

pub(super) fn verify() -> Result<()> {
    let mut fixture = workspace()?;
    let selected = fixture.start("markdown-tour", None)?;
    let unopened = ThreadId::new("background");
    unopened_events(&mut fixture, &selected, &unopened)?;
    activity_clock(&mut fixture)?;
    list_retry(&mut fixture, &selected)?;
    replay_retry(&mut fixture, &selected)?;
    late_summary_after_delete(&mut fixture)?;
    close_last_thread(&mut fixture, &selected)?;
    working_folder()?;
    active_turn_controls()?;
    scale()
}

fn late_summary_after_delete(fixture: &mut Fixture) -> Result<()> {
    let summary = make_summary(99, BASE_TIME);
    let thread = summary.info.id.clone();
    fixture.update(|view, window, cx| {
        view.apply_batch(
            vec![EngineEvent::ThreadSummaryChanged {
                summary: summary.clone(),
            }],
            window,
            cx,
        );
    })?;
    if !fixture.read(|view| view.saved_thread(&thread)) {
        return Err("the initial summary was not routed to the shell".into());
    }
    fixture.update(|view, window, cx| {
        view.apply_batch(
            vec![
                EngineEvent::ThreadDeleted {
                    thread: thread.clone(),
                },
                EngineEvent::ThreadSummaryChanged { summary },
            ],
            window,
            cx,
        );
    })?;
    if fixture.read(|view| view.saved_thread(&thread)) {
        return Err("a late summary recreated a deleted thread".into());
    }
    Ok(())
}

fn working_folder() -> Result<()> {
    use std::{fs, time::SystemTime};

    let unique = SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let scratch = std::env::temp_dir().join(format!("avcode-working-folder-{unique}"));
    let original = scratch.join("project");
    let relocated = scratch.join("moved-project");
    fs::create_dir_all(&original)?;
    let result = (|| {
        let mut fixture = workspace()?;
        fixture.update(|view, _, cx| view.use_disk_for_snapshot_folders(cx))?;
        let id = super::start_with_prompt(&mut fixture, "Read the saved thread")?;
        let mut summary = make_summary(0, BASE_TIME);
        summary.info.id = id.clone();
        summary.activity = avcode_events::ThreadActivity::Idle;
        summary.pending_permissions.clear();
        summary.working_directory = Some(original.to_string_lossy().into_owned());
        fs::rename(&original, &relocated)?;
        fixture.update(|view, window, cx| {
            view.apply_batch(
                vec![EngineEvent::ThreadSummaryChanged { summary }],
                window,
                cx,
            );
        })?;
        fixture.frame()?;
        if !fixture.window(|window, _| {
            ["working-folder-missing", "rebind-working-folder"]
                .iter()
                .all(|id| {
                    window
                        .try_find(*id)
                        .is_some_and(|element| element.visible())
                })
        })? || fixture.read(|view| view.active_tab().is_none_or(|tab| !tab.ready()))
        {
            return Err(
                "the missing folder was not surfaced while leaving the thread readable".into(),
            );
        }
        if !fixture.window(|window, _| {
            let banner = window.find("working-folder-missing").bounds();
            let message = window.find("working-folder-message").bounds();
            let recheck = window.find("recheck-working-folder").bounds();
            let choose = window.find("rebind-working-folder").bounds();
            message.right() <= recheck.left()
                && recheck.top() < message.bottom()
                && choose.bottom() > message.top()
                && recheck.top() == choose.top()
                && choose.right() == banner.right() - theme::scale::space::XL
        })? {
            return Err("working folder actions did not share the banner's right edge".into());
        }
        fixture.click(format!("folder-{}", original.display()))?;
        fixture.frame()?;
        if !fixture.window(|window, _| {
            let row_gone = window
                .try_find(format!("sidebar-item-{id}"))
                .is_none_or(|row| !row.visible());
            let missing = window
                .try_find(format!("sidebar-group-{}", original.display()))
                .is_some_and(|group| {
                    group.visible()
                        && group.expanded() == Some(false)
                        && group
                            .label()
                            .is_some_and(|label| label.contains("Folder missing"))
                });
            row_gone && missing
        })? {
            return Err("a collapsed group hid its missing folder state".into());
        }
        fs::rename(&relocated, &original)?;
        fixture.click("recheck-working-folder")?;
        fixture.frame()?;
        if fixture.window(|window, _| window.try_find("working-folder-missing").is_some())? {
            return Err("rechecking the restored folder did not clear the notice".into());
        }
        fixture.open(&id)?;
        fixture.prompt("Send after restoring the folder")?;
        fixture.wait("one accepted message in the reopened folder", |view| {
            view.active_tab().is_some_and(|tab| {
                tab.copy.borrow().items().iter().filter(|item| {
                    matches!(item, Item::User { text } if text == "Send after restoring the folder")
                }).count() == 1
            })
        })
    })();
    let cleanup = fs::remove_dir_all(scratch);
    result.and_then(|()| Ok(cleanup?))
}

fn active_turn_controls() -> Result<()> {
    let mut fixture = workspace()?;
    let parent = fixture.start("permission", None)?;
    fixture.prompt("Write the release report")?;
    let running = |view: &crate::view::WorkspaceView| {
        view.active_tab().is_some_and(|tab| {
            tab.running() && !tab.stopping() && tab.copy.borrow().pending_count() > 0
        })
    };
    fixture.wait("a permission request", running)?;
    fixture.frame()?;
    // The request takes the composer's place, and the keyboard with it.
    let card_focused = fixture.window(|window, _| {
        window
            .try_find("permission-decision")
            .is_some_and(|card| card.focused() == Some(true))
    })?;
    if !card_focused || fixture.read(crate::view::WorkspaceView::allow_quit) {
        return Err(
            "the front card did not take focus or protect the running turn from quit".into(),
        );
    }
    let child = fixture.start("permission", Some(parent.clone()))?;
    fixture.prompt("Write a child report")?;
    fixture.wait("the child’s permission request", running)?;
    fixture.open(&parent)?;
    press(&mut fixture, &["tab", "escape"])?;
    if !fixture.read(running) {
        return Err("Escape on a nested control stopped the turn".into());
    }
    fixture.click("stop")?;
    if !fixture.update(|view, window, cx| view.snapshot_composer_focused(window, cx))? {
        return Err("Stop did not return focus to the composer".into());
    }
    fixture.wait("the parent’s turn to stop", |view| !running(view))?;
    fixture.open(&child)?;
    if !fixture.read(running) || fixture.read(crate::view::WorkspaceView::allow_quit) {
        return Err("stopping the parent also stopped the child".into());
    }
    press(&mut fixture, &["escape"])?;
    if !fixture.read(running) {
        return Err("Escape stopped the child".into());
    }
    press(&mut fixture, &["cmd-."])?;
    fixture.wait(
        "quit to become available after the composer stops the child",
        crate::view::WorkspaceView::allow_quit,
    )?;
    fixture.prompt("Write another child report")?;
    fixture.wait("another permission request", running)?;
    fixture.permission_ready()?;
    fixture.click("permission-allow")?;
    if !fixture.update(|view, window, cx| view.snapshot_composer_focused(window, cx))? {
        return Err("answering a permission request did not restore composer focus".into());
    }
    fixture.wait(
        "the permission answer to finish the child turn",
        super::scenes::ended,
    )
}

fn activity_clock(fixture: &mut Fixture) -> Result<()> {
    let now = Rc::new(Cell::new(BASE_TIME + 59_999));
    let clock = now.clone();
    fixture.update(|view, _, cx| view.set_snapshot_clock(move || clock.get(), cx))?;
    // Labels change on their own only in a focused window.
    fixture.focus_window()?;
    fixture.frame()?;
    for (timestamp, expected) in [
        (BASE_TIME + 59_999, "now"),
        // The row shows the short form; its tooltip says "1m ago".
        (BASE_TIME + 60_000, "1m"),
        (BASE_TIME + 3_600_000, "1h"),
    ] {
        now.set(timestamp);
        fixture.cx.advance_clock(Duration::from_secs(60));
        fixture.frame()?;
        let visible = fixture.window(|window, _| {
            base::test_support::texts(window)
                .iter()
                .any(|text| text.visible() && text.text() == expected)
        })?;
        if !visible {
            return Err(format!("an idle clock tick did not show {expected}").into());
        }
    }
    if !fixture.update(|view, window, cx| view.snapshot_composer_focused(window, cx))? {
        return Err("an idle clock tick changed keyboard focus".into());
    }
    Ok(())
}

fn unopened_events(fixture: &mut Fixture, selected: &ThreadId, id: &ThreadId) -> Result<()> {
    let mut summary = ThreadSummary::new(
        ThreadInfo {
            id: id.clone(),
            parent: None,
            driver: DriverSpec::Scripted {
                script: "markdown-tour".into(),
            },
        },
        "New thread".into(),
        BASE_TIME - 1000,
    );
    fixture.update(|view, window, cx| {
        view.apply_batch(
            vec![EngineEvent::ThreadSummaryChanged {
                summary: summary.clone(),
            }],
            window,
            cx,
        );
    })?;
    fixture.window(|window, cx| window.input("Keep this foreground draft", cx))?;
    summary.title = "Review the unopened thread".into();
    summary.updated_at_ms = BASE_TIME;
    summary.unread = true;
    fixture.update(|view, window, cx| {
        view.apply_batch(
            vec![
                EngineEvent::Thread {
                    thread: id.clone(),
                    entry: ThreadLogEntry {
                        seq: Seq(1),
                        time_ms: BASE_TIME,
                        event: ThreadEvent::UserMessage {
                            text: summary.title.clone(),
                        },
                    },
                },
                EngineEvent::Thread {
                    thread: id.clone(),
                    entry: ThreadLogEntry {
                        seq: Seq(2),
                        time_ms: BASE_TIME,
                        event: ThreadEvent::TurnEnd {
                            failure: None,
                            stop_origin: None,
                            reason: avcode_events::StopReason::Completed,
                            detail: None,
                        },
                    },
                },
                EngineEvent::ThreadSummaryChanged { summary },
            ],
            window,
            cx,
        );
        if view.snapshot_has_tab(id)
            || view.active_tab().is_none_or(|tab| &tab.info.id != selected)
            || !view.snapshot_composer_focused(window, cx)
            || view.snapshot_composer().read(cx).value().as_ref() != "Keep this foreground draft"
        {
            return Err("background activity opened a tab or changed the foreground thread".into());
        }
        let updated = view
            .thread_rows()
            .and_then(|rows| rows.iter().find(|row| &row.summary.info.id == id));
        if updated.is_none_or(|row| {
            row.labels().title.as_ref() != "Review the unopened thread" || !row.summary.unread
        }) {
            return Err("sidebar missed the unopened thread’s activity".into());
        }
        Ok::<(), Box<dyn std::error::Error>>(())
    })?
}

fn list_retry(fixture: &mut Fixture, selected: &ThreadId) -> Result<()> {
    // Make one request fail at the event boundary. Retrying uses the real scripted engine.
    fixture.update(|view, window, cx| view.fail_snapshot_list(window, cx))?;
    fixture.frame()?;
    if fixture.read(|view| view.thread_rows().is_none_or(|rows| rows.len() < 2)) {
        return Err("a failed list request discarded visible rows".into());
    }
    fixture.click("retry-list")?;
    fixture.wait("the successful list retry", |view| {
        view.sidebar_idle() && !view.snapshot_list_failed()
    })?;
    fixture.window(|window, _| {
        if window.try_find("retry-list").is_some() {
            return Err("a successful retry left the notice in the window".into());
        }
        Ok::<(), Box<dyn std::error::Error>>(())
    })??;
    if fixture.read(|view| view.active_tab().is_none_or(|tab| &tab.info.id != selected)) {
        return Err("retrying the list switched the selected thread".into());
    }
    Ok(())
}

fn replay_retry(fixture: &mut Fixture, selected: &ThreadId) -> Result<()> {
    let view = fixture.view.clone();
    fixture.window(|window, cx| {
        view.update(cx, |view, cx| {
            view.unload_active_thread();
            view.select_thread(selected, window, cx);
            let request = view
                .active_tab()
                .and_then(|tab| tab.history.pending_request());
            view.apply_batch(
                vec![EngineEvent::CommandRejected {
                    thread: Some(selected.clone()),
                    request,
                    kind: avcode_events::RejectionKind::Storage,
                    reason: String::new(),
                }],
                window,
                cx,
            );
        });
        window.render_frame(cx);
        if window
            .try_find("retry-replay")
            .is_none_or(|button| !button.visible())
        {
            return Err("a thread replay failure left no retry button".into());
        }
        window.click("retry-replay", cx);
        Ok::<(), Box<dyn std::error::Error>>(())
    })??;
    fixture.wait("thread to reopen after the retry", |view| {
        view.active_tab()
            .is_some_and(|tab| &tab.info.id == selected && tab.ready())
    })
}

fn close_last_thread(fixture: &mut Fixture, selected: &ThreadId) -> Result<()> {
    press(fixture, &["cmd-w"])?;
    if fixture.read(|view| view.active_tab().is_some() || !view.saved_thread(selected)) {
        return Err("closing the last selected thread did not return to the shell".into());
    }
    fixture.open(selected)?;
    fixture.update(|view, _, cx| {
        if view.snapshot_composer().read(cx).value().as_ref() != "Keep this foreground draft" {
            return Err("reopening the last thread did not restore its draft".into());
        }
        Ok::<(), Box<dyn std::error::Error>>(())
    })?
}

fn scale() -> Result<()> {
    let mut fixture = workspace()?;
    fixture.wait("initial list", crate::view::WorkspaceView::sidebar_idle)?;
    let threads = (0..2000_u64)
        .map(|index| {
            let mut summary = make_summary(index, BASE_TIME);
            summary.working_directory = None;
            summary.archived = false;
            summary
        })
        .collect::<Vec<_>>();
    fixture.update(|view, window, cx| {
        view.open_snapshot_tabs(threads.iter().take(200).map(|summary| summary.info.clone()));
        view.apply_batch(
            threads
                .into_iter()
                .map(|summary| EngineEvent::ThreadSummaryChanged { summary })
                .collect(),
            window,
            cx,
        );
    })?;
    fixture.frame()?;
    let mounted = fixture.window(|window, _| {
        (0..2000_u64)
            .filter(|&index| {
                window
                    .try_find(format!("sidebar-item-{}", id(index)))
                    .is_some()
            })
            .count()
    })?;
    if !(1..=20).contains(&mounted) {
        return Err(format!("sidebar mounted {mounted} rows at 670 × 440").into());
    }
    let first = id(0);
    let second = id(199);
    fixture.open(&first)?;
    fixture.open(&second)?;
    press(&mut fixture, &["f6", "end"])?;
    if fixture.read(|view| (view.snapshot_cursor(), view.snapshot_tab_count())) != (Some(2000), 200)
    {
        return Err("keyboard could not traverse to the end of 2,000 threads with 200 tabs".into());
    }
    fixture.update(|view, window, cx| {
        view.apply_batch(
            vec![EngineEvent::Thread {
                thread: first.clone(),
                entry: ThreadLogEntry {
                    seq: Seq(1),
                    time_ms: BASE_TIME,
                    event: ThreadEvent::MessageChunk {
                        text: "A reply continued in the background.".into(),
                    },
                },
            }],
            window,
            cx,
        );
    })?;
    fixture.frame()?;
    let selected = fixture.read(|view| view.active_tab().map(|tab| tab.info.id.clone()));
    if selected != Some(second) || fixture.read(|view| view.snapshot_cursor()) != Some(2000) {
        return Err("streaming into a background tab changed the active thread or cursor".into());
    }
    fixture.open(&first)?;
    if fixture.read(super::scenes::answer_len) == 0 {
        return Err("switching back lost the reply from the background tab".into());
    }
    Ok(())
}
