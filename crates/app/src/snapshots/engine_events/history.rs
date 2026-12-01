//! Exercise replay pages, model changes and collapsed children in a windowless render.

use std::time::Duration;

use avcode_engine::{EngineConfig, Script};
use avcode_events::{
    EngineEvent, ThreadEvent, ToolCall, ToolCallContent, ToolCallId, ToolKind, ToolStatus,
};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{ListOffset, ScrollDelta, point, px, size};

use super::{Fixture, Result};
use crate::{data::PreferenceFile, snapshots::scenes, thread::Item};

pub(super) fn paging(mode: ThemeMode) -> Result<()> {
    let mut fixture = Fixture::new("long-thread", 0., size(px(960.), px(660.)), mode)?;
    scenes::history(&mut fixture)?;
    let id = fixture
        .read(|view| view.active_tab().map(|tab| tab.info.id.clone()))
        .ok_or("no thread")?;
    fixture.window(|window, cx| window.input("Keep my draft while paging", cx))?;
    fixture.update(|view, _, _| view.unload_active_thread())?;
    fixture.open(&id)?;
    let loaded = fixture.read(|view| {
        view.active_tab()
            .map_or(0, |tab| tab.copy.borrow().timeline.prompts().len())
    });
    if loaded == 0 || loaded >= 500 {
        return Err("opening did not load just the newest page".into());
    }
    check_copy_scope(&mut fixture)?;
    let list = fixture
        .read(|view| view.active_tab().map(|tab| tab.list.clone()))
        .ok_or("no list")?;
    list.scroll_to(ListOffset {
        item_ix: 2,
        offset_in_item: px(3.),
    });
    fixture.frame()?;
    fixture.window(|window, cx| {
        window.scroll(
            "conversation",
            ScrollDelta::Pixels(point(px(0.), px(2.))),
            cx,
        );
    })?;
    let anchor = fixture
        .read(|view| view.active_tab().and_then(|tab| tab.anchor()))
        .ok_or("no anchor")?;
    fixture.wait("older page after a scroll near the top", |view| {
        view.active_tab()
            .is_some_and(|tab| tab.copy.borrow().timeline.prompts().len() > loaded)
    })?;
    if !fixture.read(|view| {
        view.active_tab().is_some_and(|tab| {
            tab.anchor().is_some_and(|(seq, position)| {
                seq == anchor.0 && position.offset_in_item == anchor.1.offset_in_item
            }) && tab.draft.as_ref() == "Keep my draft while paging"
        })
    }) {
        return Err("the older page moved the reading position or draft".into());
    }
    catch_up(&mut fixture)
}

fn check_copy_scope(fixture: &mut Fixture) -> Result<()> {
    fixture.window(|window, cx| window.press("cmd-shift-c", cx))?;
    let copy = fixture.window(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))?;
    if copy.is_none_or(|copy| !copy.contains("loaded history only")) {
        return Err("a partial export did not say it covered loaded history".into());
    }
    fixture.window(|window, cx| window.press("cmd-f", cx))?;
    fixture.frame()?;
    if !fixture.window(|window, _| window.try_find("thread-search").is_some())? {
        return Err("search was unavailable while older history remained".into());
    }
    fixture.window(|window, cx| window.press("escape", cx))
}

fn catch_up(fixture: &mut Fixture) -> Result<()> {
    let anchor = fixture.read(|view| view.active_tab().and_then(|tab| tab.anchor()));
    let requested = fixture.update(|view, window, cx| {
        view.apply_batch(vec![EngineEvent::ThreadStreamLagged], window, cx);
        view.active_tab()
            .is_some_and(|tab| tab.history.recovering())
    })?;
    if !requested {
        return Err("the lag notice did not request a replay".into());
    }
    fixture.wait("lag catch-up to settle", |view| {
        view.active_tab()
            .is_some_and(|tab| !tab.history.recovering())
    })?;
    if fixture.read(|view| view.active_tab().and_then(|tab| tab.anchor())) != anchor {
        return Err("lag recovery moved the reading position".into());
    }
    Ok(())
}

pub(super) fn history_markers(mode: ThemeMode) -> Result<()> {
    let mut call = ToolCall::new(
        ToolCallId::new("shortened"),
        "Read long result",
        ToolKind::Read,
    );
    call.status = ToolStatus::Failed;
    call.content.push(ToolCallContent::Truncated {
        omitted_bytes: None,
        original_bytes: 96_000,
    });
    let config = EngineConfig::default().script_delay_factor(0.).script(
        "history-notices",
        Script::new()
            .emit(Duration::ZERO, ThreadEvent::LogEntryUnreadable)
            .emit(
                Duration::ZERO,
                ThreadEvent::ThreadModelReported {
                    model: "first-model".into(),
                },
            )
            .emit(Duration::ZERO, ThreadEvent::ToolCall(call)),
    );
    let mut fixture = Fixture::with_config(config, size(px(960.), px(660.)), mode)?;
    let id = fixture.start("history-notices", None)?;
    fixture.prompt("Review previous work")?;
    fixture.wait("reported model and completed turn", |view| {
        scenes::ended(view)
            && view
                .active_tab()
                .is_some_and(|tab| tab.copy.borrow().model() == Some("first-model"))
    })?;
    let mut summary = fixture
        .read(|view| {
            view.thread_rows()?
                .iter()
                .find(|row| {
                    row.summary.info.id == id && row.labels().description.contains("first-model")
                })
                .map(|row| (*row.summary).clone())
        })
        .ok_or("the sidebar tooltip did not include the saved model")?;
    summary.model = Some("new-model".into());
    let (tool, seq) = fixture
        .read(|view| {
            let tab = view.active_tab()?;
            let copy = tab.copy.borrow();
            Some((
                copy.items()
                    .iter()
                    .position(|item| matches!(item, Item::Tool(_)))?,
                copy.last_seq()?.next(),
            ))
        })
        .ok_or("no tool result")?;
    fixture.update(|view, window, cx| {
        view.toggle_item(&id, tool, cx);
        view.apply_batch(
            vec![
                EngineEvent::Thread {
                    thread: id.clone(),
                    entry: avcode_events::ThreadLogEntry {
                        seq,
                        time_ms: 0,
                        event: ThreadEvent::ThreadModelReported {
                            model: "new-model".into(),
                        },
                    },
                },
                EngineEvent::ThreadSummaryChanged { summary },
            ],
            window,
            cx,
        );
    })?;
    scenes::scroll_to(&mut fixture, 0)?;
    if !fixture.window(|window, _| {
        window.try_find("history-notice").is_some() && window.try_find("thread-model").is_some()
    })? {
        return Err("the unreadable history row or model label did not render".into());
    }
    if !fixture.read(|view| {
        view.active_tab()
            .is_some_and(|tab| tab.copy.borrow().model() == Some("new-model"))
    }) {
        return Err("the model report did not update the label".into());
    }
    super::capture(&mut fixture, "history-markers", mode)?;
    fixture.window(|window, cx| window.press("cmd-shift-c", cx))?;
    if !fixture.window(|_, cx| {
        cx.read_from_clipboard()
            .and_then(|item| item.text())
            .is_some_and(|copy| {
                copy.contains("shortened by") && copy.contains("history couldn’t be read")
            })
    })? {
        return Err("the history export omitted the unreadable or shortened-content note".into());
    }
    Ok(())
}

pub(super) fn children(mode: ThemeMode) -> Result<()> {
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(1);
    let path = std::env::temp_dir().join(format!(
        "avcode-snapshot-children-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let result = child_disclosure(&path, mode);
    let _ = std::fs::remove_file(&path);
    result
}

fn child_disclosure(path: &std::path::Path, mode: ThemeMode) -> Result<()> {
    let mut fixture = Fixture::workspace_with_preferences(
        EngineConfig::default().script_delay_factor(0.),
        size(px(960.), px(660.)),
        mode,
        false,
        PreferenceFile::open(path.to_owned()),
    )?;
    let parent = fixture.start("markdown-tour", None)?;
    let child = fixture.start("permission", Some(parent.clone()))?;
    fixture.prompt("Wait for permission")?;
    fixture.wait("child needs permission", |view| {
        view.snapshot_attention_count() == 1
    })?;
    fixture.click(format!("children-{parent}"))?;
    fixture.frame()?;
    let prefs = PreferenceFile::open(path.to_owned());
    if !prefs.value.collapsed_parents.contains(&parent)
        || !fixture.read(|view| {
            view.thread_rows().is_some_and(|rows| {
                rows.iter().any(|row| {
                    row.summary.info.id == parent
                        && row.children_expanded == Some(false)
                        && row.child_needs_attention
                })
            })
        })
        || fixture.window(|window, _| window.try_find(format!("sidebar-{child}")).is_some())?
    {
        return Err("collapsing a parent did not persist or retain child attention".into());
    }
    super::capture(&mut fixture, "collapsed-children", mode)?;
    fixture.click(format!("children-{parent}"))?;
    fixture.frame()?;
    if !fixture.window(|window, _| window.try_find(format!("sidebar-{child}")).is_some())? {
        return Err("expanding a parent did not restore its child".into());
    }
    Ok(())
}
